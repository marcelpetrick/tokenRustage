// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use blake2::{Blake2s256, Digest};
use jiff::{civil::Date, tz::TimeZone};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params, types::ValueRef};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use walkdir::WalkDir;

use crate::archive::{
    Archive, events, merge_spellings, meta, put_account, put_event, put_quota, set_meta,
};
use crate::discovery::{Account, Paths, display_path};
use crate::records::{self, Context, Event, Quota, Tool, Usage, date_time};

const SAMPLE: u64 = 256;

#[derive(Default)]
pub struct Scan {
    pub files_seen: usize,
    pub files_read: usize,
    pub bytes_read: u64,
    pub events_changed: usize,
    pub quota_updates: usize,
    pub errors: usize,
    pub problems: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
struct Cursor {
    #[serde(flatten)]
    context: Context,
    #[serde(rename = "_tokenusage2_file_checkpoint", default)]
    checkpoint: String,
}

struct FileState {
    inode: u64,
    size: u64,
    mtime_ns: i64,
    offset: u64,
    account: String,
    cursor: String,
}

fn signature(metadata: &Metadata) -> (u64, u64, i64) {
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        metadata.ino() & (i64::MAX as u64)
    };
    #[cfg(not(unix))]
    let inode = 0;
    let nanos = metadata
        .modified()
        .ok()
        .map_or(0, |time| match time.duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
        });
    (inode, metadata.len(), nanos)
}

fn checkpoint(handle: &mut File, offset: u64) -> io::Result<String> {
    let mut digest = Blake2s256::new();
    digest.update(offset.to_be_bytes());
    let positions = BTreeSet::from([
        0,
        (offset / 2).saturating_sub(SAMPLE / 2),
        offset.saturating_sub(SAMPLE),
    ]);
    let mut chunk = [0; SAMPLE as usize];
    for start in positions {
        let read = SAMPLE.min(offset - start) as usize;
        handle.seek(SeekFrom::Start(start))?;
        handle.read_exact(&mut chunk[..read])?;
        digest.update(start.to_be_bytes());
        digest.update((read as u32).to_be_bytes());
        digest.update(&chunk[..read]);
    }
    Ok(hex::encode(digest.finalize()))
}

fn prior(conn: &Connection, path: &str) -> rusqlite::Result<Option<FileState>> {
    conn.prepare_cached("SELECT inode,size,mtime_ns,offset,account,ctx FROM files WHERE path=?1")?
        .query_row([path], |row| {
            Ok(FileState {
                inode: row.get(0)?,
                size: row.get(1)?,
                mtime_ns: row.get(2)?,
                offset: row.get(3)?,
                account: row.get(4)?,
                cursor: row.get(5)?,
            })
        })
        .optional()
}

fn read_log(conn: &Connection, path: &Path, account: &Account, report: &mut Scan) -> Result<()> {
    let file = File::open(path)?;
    let (inode, size, mtime_ns) = signature(&file.metadata()?);
    report.files_seen += 1;
    let name = path.to_string_lossy();
    let old = prior(conn, &name)?;
    if old.as_ref().is_some_and(|s| {
        s.inode == inode && s.size == size && s.mtime_ns == mtime_ns && s.account == account.id
    }) {
        return Ok(());
    }

    // Only advance an offset once its exact processed bytes have been committed.
    let mut handle = file;
    let mut cursor = Cursor::default();
    let mut start = 0;
    if let Some(state) =
        old.filter(|s| s.inode == inode && s.offset <= size && s.account == account.id)
        && let Ok(saved) = serde_json::from_str::<Cursor>(&state.cursor)
        && checkpoint(&mut handle, state.offset).ok().as_ref() == Some(&saved.checkpoint)
    {
        cursor = saved;
        start = state.offset;
    }
    if account.tool == Tool::Codex && cursor.context.thread.is_empty() {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let split = stem.char_indices().rev().nth(35).map_or(0, |(pos, _)| pos);
        cursor.context.thread = stem[split..].to_owned();
    }
    handle.seek(SeekFrom::Start(start))?;
    let mut input = BufReader::new(handle.take(size - start));
    let mut offset = start;
    let mut line = Vec::new();
    let mut quotas = Vec::new();
    let mut latest = BTreeMap::<String, Quota>::new();
    while input.read_until(b'\n', &mut line)? > 0 {
        if line.last() != Some(&b'\n') {
            break;
        }
        offset += line.len() as u64;
        let parsed = if account.tool == Tool::Codex {
            records::codex(&account.id, &mut cursor.context, &line, &mut quotas)
        } else {
            records::claude(&account.id, &line)
        };
        match parsed {
            Ok(Some(event)) => report.events_changed += put_event(conn, &event)?,
            Ok(None) => {}
            Err(_) => report.errors += 1,
        }
        for quota in quotas.drain(..) {
            if latest
                .get(&quota.window)
                .is_none_or(|old| quota.observed_at >= old.observed_at)
            {
                latest.insert(quota.window.clone(), quota);
            }
        }
        line.clear();
    }
    cursor.checkpoint = checkpoint(&mut input.into_inner().into_inner(), offset)?;
    for quota in latest.into_values() {
        report.quota_updates += put_quota(conn, quota)?;
    }
    conn.prepare_cached("INSERT INTO files VALUES (?1,?2,?3,?4,?5,?6,?7)
        ON CONFLICT(path) DO UPDATE SET account=excluded.account,inode=excluded.inode,size=excluded.size,mtime_ns=excluded.mtime_ns,offset=excluded.offset,ctx=excluded.ctx")?
        .execute(params![name, account.id, inode, size, mtime_ns, offset, serde_json::to_string(&cursor)?])?;
    report.files_read += 1;
    report.bytes_read += offset - start;
    Ok(())
}

fn read_opencode(conn: &Connection, account: &Account, report: &mut Scan) -> Result<()> {
    let key = format!("opencode-watermark:{}", account.id);
    let before = meta(conn, &key)?
        .and_then(|n| n.parse().ok())
        .unwrap_or(0_i64);
    let attempt = || -> Result<(i64, usize, usize)> {
        let input = Connection::open_with_flags(&account.home, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut query = input.prepare("SELECT id, time_updated, data FROM message WHERE time_updated >= ?1 ORDER BY time_updated")?;
        let mut rows = query.query([before])?;
        let (mut mark, mut count, mut errors) = (before, 0, 0);
        while let Some(row) = rows.next()? {
            if let ValueRef::Integer(stamp) = row.get_ref(1)? {
                mark = mark.max(stamp);
            }
            let (Ok(id), Ok(ValueRef::Text(data) | ValueRef::Blob(data))) =
                (row.get::<_, String>(0), row.get_ref(2))
            else {
                errors += 1;
                continue;
            };
            match records::opencode(&account.id, &id, data) {
                Ok(Some(event)) => count += put_event(conn, &event)?,
                Ok(None) => {}
                Err(_) => errors += 1,
            }
        }
        Ok((mark, count, errors))
    };
    conn.execute_batch("SAVEPOINT opencode_scan")?;
    match attempt() {
        Ok((mark, count, errors)) => {
            set_meta(conn, &key, &mark.to_string())?;
            conn.execute_batch("RELEASE opencode_scan")?;
            report.files_seen += 1;
            report.files_read += usize::from(count > 0);
            report.events_changed += count;
            report.errors += errors;
        }
        Err(error) => {
            conn.execute_batch("ROLLBACK TO opencode_scan; RELEASE opencode_scan")?;
            report
                .problems
                .push(format!("{}: {error}", account.home.display()));
        }
    }
    Ok(())
}

fn quota_files(
    conn: &Connection,
    account: &Account,
    paths: &Paths,
    claude_homes: usize,
    report: &mut Scan,
) -> Result<()> {
    let mut files: Vec<_> = fs::read_dir(&account.home)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            (name.contains("rate-limit") && name.ends_with(".json")).then(|| entry.path())
        })
        .collect();
    if account.home == paths.home.join(".claude") || claude_homes == 1 {
        files.extend(
            fs::read_dir(&paths.state)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path().join("quota/claude.json")),
        );
    }
    files.sort();
    for path in files {
        if let Ok(bytes) = fs::read(&path)
            && let Ok(data) = serde_json::from_slice::<Value>(&bytes)
            && (data["source"].is_null() || data["source"] == "claude")
        {
            let modified = path
                .metadata()
                .ok()
                .map_or(0.0, |m| signature(&m).2 as f64 / 1e9);
            for quota in records::claude_quotas(
                &account.id,
                &data,
                modified,
                &display_path(&path, &paths.home),
            ) {
                report.quota_updates += put_quota(conn, quota)?;
            }
        }
    }
    Ok(())
}

fn stored_days(data: &Value) -> impl Iterator<Item = (Date, &serde_json::Map<String, Value>)> {
    data["dailyModelTokens"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|day| {
            let date = day["date"].as_str()?.parse::<Date>().ok()?;
            (2..=9998)
                .contains(&date.year())
                .then_some((date, day["tokensByModel"].as_object()?))
        })
}

fn cache_scale(data: &Value, requests: &[Event], first: Option<Date>) -> (f64, usize) {
    let mut logged = BTreeMap::new();
    for event in requests {
        if let Some(date) = date_time(event.ts).map(|t| t.to_zoned_datetime(TimeZone::UTC).date()) {
            *logged.entry((date, event.model.as_str())).or_insert(0.0) +=
                event.usage.total() as f64;
        }
    }
    let computed = data["lastComputedDate"]
        .as_str()
        .and_then(|str| str.parse::<Date>().ok());
    let mut pairs = Vec::new();
    for (date, models) in stored_days(data) {
        if first.is_some_and(|start| date <= start) || computed.is_some_and(|end| date >= end) {
            continue;
        }
        let (mut cached, mut measured) = (0.0, 0.0);
        for (model, count) in models {
            let tokens = records::count(count);
            if let Some(usage) = logged.get(&(date, model.as_str())).filter(|_| tokens > 0) {
                cached += tokens as f64;
                measured += usage;
            }
        }
        if cached > 0.0 {
            pairs.push((cached, measured));
        }
    }
    if pairs.is_empty() {
        return (1.0, 0);
    }
    pairs.sort_by(|(a, b), (c, d)| (b / a).total_cmp(&(d / c)));
    let middle = pairs.len() / 2;
    let (a, b) = pairs[(pairs.len() - 1) / 2];
    let (c, d) = pairs[middle];
    let threshold = (b / a + d / c) / 4.0;
    let mut count = 0;
    let (mut cached, mut measured) = (0.0, 0.0);
    for (a, b) in pairs {
        if b / a >= threshold {
            count += 1;
            cached += a;
            measured += b;
        }
    }
    ((measured / cached).min(1.0), count)
}

fn backfill(conn: &Connection, account: &Account, report: &mut Scan) -> Result<()> {
    let path = account.home.join("stats-cache.json");
    let Ok(stat) = path.metadata() else {
        return Ok(());
    };
    let (_, size, modified) = signature(&stat);
    let prefix = format!("claude-daily:{}:", account.id);
    let sql =
        "SELECT min(ts), count(*) FROM events WHERE account=?1 AND key NOT LIKE 'claude-daily:%'";
    let (first_ts, own): (Option<f64>, u64) =
        conn.query_row(sql, [&account.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let first = first_ts
        .and_then(date_time)
        .map(|t| t.to_zoned_datetime(TimeZone::UTC).date());
    let mirror: Option<String> = conn.query_row("SELECT owner FROM copies WHERE account=?1 GROUP BY owner HAVING count(*) > ?2 ORDER BY count(*) DESC LIMIT 1", params![account.id, own], |r| r.get(0)).optional()?;
    let boundary = first.map_or("None".into(), |d| d.to_string());
    let source = mirror.as_deref().unwrap_or("None");
    let tag = format!("v4:{size}:{modified}:{boundary}:{source}");
    let key = format!("statscache:{}", account.id);
    let older = meta(conn, &key)?;
    let rule = older
        .as_deref()
        .and_then(|s| s.strip_prefix('v'))
        .and_then(|s| s.split(':').next())
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    if older.as_deref() == Some(&tag) || rule > 4 {
        return Ok(());
    }

    let scale_key = format!("statscache-scale:{}", account.id);
    if mirror.is_some() {
        report.events_changed += conn.execute(
            "DELETE FROM events WHERE account=?1 AND key LIKE 'claude-daily:%'",
            [&account.id],
        )?;
        conn.execute("DELETE FROM meta WHERE key=?1", [&scale_key])?;
        set_meta(conn, &key, &tag)?;
        return Ok(());
    }
    let data: Value = match fs::read(&path)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?))
    {
        Ok(data) => data,
        Err(error) => {
            report.problems.push(format!("{}: {error}", path.display()));
            return Ok(());
        }
    };
    report.events_changed += conn.execute(
        "DELETE FROM events WHERE account=?1 AND key LIKE 'claude-daily:%'",
        [&account.id],
    )?;
    let requests = events(conn, Some(&account.id))?;
    let (scale, days) = cache_scale(&data, &requests, first);
    for (date, models) in stored_days(&data) {
        if first.is_some_and(|start| date >= start) {
            continue;
        }
        let ts = TimeZone::UTC
            .to_timestamp(date.at(12, 0, 0, 0))
            .unwrap()
            .as_second() as f64;
        for (model, raw) in models {
            let unsplit = (records::count(raw) as f64 * scale).round_ties_even() as u64;
            if unsplit == 0 {
                continue;
            }
            let event = Event {
                key: format!("{prefix}{date}:{model}"),
                ts,
                account: account.id.clone(),
                tool: Tool::Claude,
                model: model.clone(),
                route: if model.starts_with("claude-") {
                    "anthropic"
                } else {
                    ""
                }
                .into(),
                project: "(retained daily total)".into(),
                session: String::new(),
                usage: Usage {
                    unsplit,
                    ..Usage::default()
                },
            };
            report.events_changed += put_event(conn, &event)?;
        }
    }
    set_meta(conn, &key, &tag)?;
    set_meta(conn, &scale_key, &format!("{scale:.6}:{days}"))?;
    Ok(())
}

fn scan_log_batch(
    archive: &mut Archive,
    batch: &[(&Account, PathBuf)],
    report: &mut Scan,
) -> Result<()> {
    let mut tx = archive.write()?;
    for (account, path) in batch {
        let savepoint = tx.savepoint()?;
        let mut file = Scan::default();
        match read_log(&savepoint, path, account, &mut file) {
            Ok(()) => {
                savepoint.commit()?;
                report.files_seen += file.files_seen;
                report.files_read += file.files_read;
                report.bytes_read += file.bytes_read;
                report.events_changed += file.events_changed;
                report.quota_updates += file.quota_updates;
                report.errors += file.errors;
            }
            Err(error) if error.downcast_ref::<io::Error>().is_some() => {
                savepoint.finish()?;
                report.problems.push(format!("{}: {error}", path.display()));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(tx.commit()?)
}

pub fn scan(archive: &mut Archive, accounts: &[Account], paths: &Paths, now: f64) -> Result<Scan> {
    let mut report = Scan::default();
    let mut jobs = Vec::new();
    for account in accounts {
        let roots: &[(&str, &str)] = match account.tool {
            Tool::Claude => &[("projects", "")],
            Tool::Codex => &[("sessions", "rollout-"), ("archived_sessions", "rollout-")],
            Tool::Opencode => &[],
        };
        for (dir, prefix) in roots {
            for entry in WalkDir::new(account.home.join(dir))
                .sort_by_file_name()
                .into_iter()
                .filter_map(Result::ok)
            {
                let name = entry.file_name().to_string_lossy();
                if entry.file_type().is_file()
                    && name.starts_with(prefix)
                    && name.ends_with(".jsonl")
                {
                    jobs.push((account, entry.into_path()));
                }
            }
        }
    }
    {
        let tx = archive.write()?;
        merge_spellings(&tx, accounts)?;
        for account in accounts {
            put_account(&tx, account, now)?;
        }
        tx.commit()?;
    }
    for batch in jobs.chunks(64) {
        scan_log_batch(archive, batch, &mut report)?;
    }
    let tx = archive.write()?;
    let claude_homes = accounts.iter().filter(|a| a.tool == Tool::Claude).count();
    for account in accounts {
        match account.tool {
            Tool::Opencode => read_opencode(&tx, account, &mut report)?,
            Tool::Claude => {
                backfill(&tx, account, &mut report)?;
                quota_files(&tx, account, paths, claude_homes, &mut report)?;
            }
            Tool::Codex => {}
        }
    }
    tx.commit()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn transcript(day: u8, id: &str, input: u64) -> String {
        format!(
            "{}\n",
            json!({
                "type": "assistant", "timestamp": format!("2026-11-{day:02}T11:00:00Z"),
                "requestId": format!("req_{id}"),
                "message": {"id": id, "model": "claude-sonnet-4-6", "usage": {"input_tokens": input}}
            })
        )
    }

    #[test]
    fn cache_calibration_uses_complete_days_and_drops_outliers() {
        let rows = [(21, 100), (22, 50), (23, 50), (24, 10), (25, 100)];
        let mut requests = rows
            .iter()
            .map(|&(day, input)| {
                records::claude(
                    "fixture",
                    transcript(day, &day.to_string(), input).as_bytes(),
                )
                .unwrap()
                .unwrap()
            })
            .collect::<Vec<_>>();
        let mut invalid = requests[0].clone();
        invalid.ts = f64::INFINITY;
        requests.push(invalid);
        let days = rows.map(|(day, _)| {
            json!({
                "date": format!("2026-11-{day}"),
                "tokensByModel": {"claude-sonnet-4-6": 100}
            })
        });
        let cache = json!({"lastComputedDate": "2026-11-25", "dailyModelTokens": days});
        let first = Some("2026-11-21".parse().unwrap());
        assert_eq!(cache_scale(&cache, &requests, first), (0.5, 2));
        assert_eq!(cache_scale(&cache, &requests[0..1], first), (1.0, 0));
    }

    #[test]
    fn batch_continues_after_a_disappearing_log_and_rolls_back_a_failed_write() {
        let dir = tempfile::tempdir().unwrap();
        let account = Account {
            id: "fixture".into(),
            tool: Tool::Claude,
            home: dir.path().into(),
            label: String::new(),
            identity: None,
            plan: None,
            origin: String::new(),
            running: 0,
        };
        let gone = dir.path().join("gone.jsonl");
        let good = dir.path().join("good.jsonl");
        let rejected = dir.path().join("rejected.jsonl");
        fs::write(&gone, transcript(23, "gone", 10)).unwrap();
        fs::write(&good, transcript(23, "good", 20)).unwrap();
        fs::write(&rejected, transcript(23, "rejected", 30)).unwrap();
        let mut archive = Archive::open(None).unwrap();
        let jobs = [(&account, gone.clone()), (&account, good)];
        fs::remove_file(&gone).unwrap();
        archive
            .connection
            .execute_batch(
                "CREATE TRIGGER reject_event BEFORE INSERT ON events
             WHEN NEW.key = 'claude:rejected:req_rejected'
             BEGIN SELECT RAISE(ABORT, 'rejected fixture event'); END;",
            )
            .unwrap();
        let mut failing = jobs.to_vec();
        failing.push((&account, rejected));
        let error = scan_log_batch(&mut archive, &failing, &mut Scan::default()).unwrap_err();
        assert!(error.to_string().contains("rejected fixture event"));
        assert!(archive.events().unwrap().is_empty());
        let mut report = Scan::default();
        scan_log_batch(&mut archive, &jobs, &mut report).unwrap();
        assert_eq!(
            (report.files_seen, report.files_read, report.events_changed),
            (1, 1, 1)
        );
        assert_eq!(report.problems.len(), 1);
        assert!(report.problems[0].contains(&*gone.to_string_lossy()));
        assert_eq!(archive.events().unwrap()[0].usage.total(), 20);
    }

    #[cfg(unix)]
    #[test]
    fn file_signature_has_a_signed_timestamp() {
        let file = tempfile::tempfile().unwrap();
        let modified = UNIX_EPOCH - std::time::Duration::from_secs(3);
        file.set_modified(modified).unwrap();
        assert_eq!(signature(&file.metadata().unwrap()).2, -3_000_000_000);
    }
}
