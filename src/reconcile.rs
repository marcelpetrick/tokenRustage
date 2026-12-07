// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::discovery::{Account, Env, Paths, expand};
use crate::records::{Event, Tool};
use crate::snapshot::compact;
use rusqlite::{Connection, OpenFlags};

fn native_totals(account: &Account, paths: &Paths, env: &Env) -> BTreeMap<String, u64> {
    let configured = fs::read_to_string(account.home.join("config.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|table| {
            table
                .get("sqlite_home")?
                .as_str()
                .map(|raw| expand(raw, &paths.home, env))
        });
    let roots = configured.into_iter().chain([account.home.clone()]);
    let file = roots
        .filter_map(|dir| fs::read_dir(dir).ok())
        .find_map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter_map(|path| db_version(&path).map(|version| (version, path)))
                .max()
                .map(|(_, path)| path)
        });
    let Some(connection) = file
        .and_then(|path| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok())
    else {
        return BTreeMap::new();
    };
    let _ = connection.busy_timeout(Duration::from_secs(1));
    let Ok(mut statement) = connection.prepare("SELECT id, coalesce(tokens_used,0) FROM threads")
    else {
        return BTreeMap::new();
    };
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

fn db_version(path: &Path) -> Option<i32> {
    if path.extension()?.to_str()? != "sqlite" {
        return None;
    }
    Some(
        path.file_stem()?
            .to_str()?
            .strip_prefix("state_")?
            .parse()
            .unwrap_or(-1),
    )
}

fn restarts(key: &str) -> u64 {
    key.rsplit(':')
        .next()
        .and_then(|tail| tail.strip_prefix('r'))
        .and_then(|raw| raw.parse().ok())
        .unwrap_or_default()
}

pub fn summary(
    account: &Account,
    events: &[Event],
    scale: Option<&str>,
    paths: &Paths,
    env: &Env,
) -> Option<String> {
    let mine = events.iter().filter(|e| e.account == account.id);
    match account.tool {
        Tool::Claude => {
            let (mut transcript, mut retained) = (0.0, 0.0);
            for event in mine {
                if event.usage.unsplit > 0 {
                    retained += event.usage.unsplit as f64;
                } else {
                    transcript += event.usage.total() as f64;
                }
            }
            if transcript + retained == 0.0 {
                return None;
            }
            let mut line = format!(
                "{} from transcripts + {} retained daily totals",
                compact(transcript),
                compact(retained)
            );
            if let Some(scale) = scale {
                use std::fmt::Write;
                let measured = scale.split_once(':').and_then(|(factor, days)| {
                    Some((factor.parse::<f64>().ok()?, days.parse::<u64>().ok()?))
                });
                if let Some((factor, days)) = measured.filter(|(_, days)| *days > 0) {
                    let unit = if days == 1 { "day" } else { "days" };
                    let _ = write!(
                        line,
                        " (stats-cache scaled by {factor:.2}, measured on {days} {unit})"
                    );
                } else {
                    line.push_str(" (stats-cache: no whole day shared with transcripts)");
                }
            }
            Some(line)
        }
        Tool::Codex => {
            let native = native_totals(account, paths, env);
            let comparable = mine.filter(|e| native.contains_key(&e.session));
            let mut latest = BTreeMap::<&str, u64>::new();
            for event in comparable.clone() {
                let max = latest.entry(&event.session).or_default();
                *max = (*max).max(restarts(&event.key));
            }
            let total = latest
                .keys()
                .map(|session| native[*session] as f64)
                .sum::<f64>();
            if total == 0.0 {
                return None;
            }
            let (mut parsed, mut past) = (0.0, 0.0);
            for event in comparable {
                if restarts(&event.key) < latest[event.session.as_str()] {
                    past += event.usage.total() as f64;
                } else {
                    parsed += event.usage.total() as f64;
                }
            }
            let mut line = format!(
                "parsed {} vs Codex threads.tokens_used {} ({:+.1}%)",
                compact(parsed),
                compact(total),
                100.0 * (parsed - total) / total
            );
            if past > 0.0 {
                use std::fmt::Write;
                let restarted = latest.values().filter(|&&n| n > 0).count();
                let _ = write!(
                    line,
                    "; {} more before compaction across {restarted} thread(s)",
                    compact(past)
                );
            }
            Some(line)
        }
        Tool::Opencode => None,
    }
}

#[cfg(all(test, unix))]
#[test]
fn ignores_non_utf8_database_names() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let path = Path::new(OsStr::from_bytes(b"state_\xff.sqlite"));
    assert_eq!(db_version(path), None);
}
