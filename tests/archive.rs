// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use rusqlite::{Connection, params};
use serde_json::json;
use tempfile::tempdir;
use tokenrustage::archive::Archive;
use tokenrustage::discovery::{Config, Env, Paths, discover};
use tokenrustage::ingest::scan;

fn write(home: &Path, name: &str, body: impl AsRef<[u8]>) {
    let path = home.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn transcript(day: u8, id: &str, input: u64) -> String {
    format!(
        "{}\n",
        json!({
            "type":"assistant", "timestamp":format!("2026-11-{day:02}T11:00:00Z"),
            "requestId":format!("req_{id}"),"message":{"id":id,"model":"claude-sonnet-4-6","usage":{"input_tokens":input},"content":"private fixture text"}
        })
    )
}

#[test]
fn scans_agents_reuses_offsets_rolls_back_bad_sources_and_retains_history() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let paths = Paths::new(home.into(), &Env::new());
    let transcript_path = ".claude/projects/example/log.jsonl";
    write(
        home,
        transcript_path,
        format!(
            "{}{}",
            transcript(23, "first", 10),
            transcript(24, "second", 20)
        ),
    );
    write(
        home,
        ".claude-mirror/projects/example/log.jsonl",
        format!(
            "{}{}",
            transcript(23, "first", 10),
            transcript(24, "second", 20)
        ),
    );
    write(
        home,
        ".claude-mirror/stats-cache.json",
        r#"{"dailyModelTokens":[{"date":"2026-11-20","tokensByModel":{"claude-sonnet-4-6":400}}]}"#,
    );
    write(
        home,
        ".claude/stats-cache.json",
        r#"{"lastComputedDate":"2026-11-25","dailyModelTokens":[
      {"date":"2026-11-21","tokensByModel":{"claude-sonnet-4-6":100,"proxy-model":30,"nothing":0}},
      {"date":"2026-11-23","tokensByModel":{"claude-sonnet-4-6":20}},
      {"date":"2026-11-24","tokensByModel":{"claude-sonnet-4-6":40}},
      {"date":"invalid","tokensByModel":{"skip":4}}
    ]}"#,
    );
    write(
        home,
        ".claude/acct-rate-limit.json",
        r#"{"updated_at":42,"five_hour":{"used_percentage":90}}"#,
    );
    write(
        home,
        ".claude/wrong-rate-limit.json",
        r#"{"source":"other"}"#,
    );
    write(
        home,
        ".local/state/bar/quota/claude.json",
        r#"{"updated_at":43,"five_hour":{"used_percentage":91}}"#,
    );
    write(
        home,
        ".codex/sessions/rollout-2026-11-24-a-b-c-d-e-f-g-h-i-j-k-l-m-n-o-p.jsonl",
        concat!(
            r#"{"type":"session_meta","payload":{"id":"fixture","cwd":"/sample"}}"#,
            "\n",
            r#"{"type":"turn_context","payload":{"model":"gpt-5.4"}}"#,
            "\n",
            r#"{"type":"event_msg","timestamp":"2026-11-24T11:00:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":60,"cached_input_tokens":20},"total_token_usage":{"total_tokens":60}},"rate_limits":{"primary":{"used_percent":10,"window_minutes":300}}}}"#,
            "\n",
            r#"{"type":"event_msg","timestamp":"2026-11-24T10:00:00Z","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":1,"window_minutes":300}}}}"#,
            "\n"
        ),
    );
    write(home, ".codex/sessions/ignore.jsonl", "");
    write(home, ".claude/malformed-rate-limit.json", "{");
    write(
        home,
        ".claude/explicit-rate-limit.json",
        r#"{"updated_at":41,"source":"claude","five_hour":{"used_percentage":70}}"#,
    );
    write(
        home,
        ".claude/projects/example/README.txt",
        "not a transcript",
    );

    fs::create_dir_all(home.join(".local/state/missing")).unwrap();
    write(home, ".local/share/opencode/opencode.db", "");
    let open = Connection::open(home.join(".local/share/opencode/opencode.db")).unwrap();
    open.execute_batch("CREATE TABLE message(id TEXT,time_updated,data);")
        .unwrap();
    open.execute("INSERT INTO message VALUES ('fixture',5,?1)", [r#"{"role":"assistant","time":{"created":1795520000000},"tokens":{"input":10,"output":6,"reasoning":3,"cache":{"read":100,"write":2}}}"#]).unwrap();
    open.execute(
        "INSERT INTO message VALUES ('user-prompt',7,?1)",
        [r#"{"role":"user","time":{"created":1795520000001},"tokens":{"input":123}}"#],
    )
    .unwrap();
    open.execute_batch(
        "INSERT INTO message VALUES ('bad-column',6,9),('bad-json','not-a-stamp','{');",
    )
    .unwrap();
    write(home, "unusable.db", "garbage");
    let mut config = Config::default();
    config.discovery.opencode_dbs.push("~/unusable.db".into());
    let found = discover(&paths, &Env::new(), &config, &home.join("proc"));
    let file = home.join("archives/nested/test.sqlite");
    let mut archive = Archive::open(Some(&file)).unwrap();
    let mut peer = Archive::open(Some(&file)).unwrap();
    let first = scan(&mut archive, &found.accounts, &paths, 1_795_600_000.0).unwrap();
    assert_eq!(
        (first.events_changed, first.errors, first.problems.len()),
        (6, 2, 1)
    );
    assert_eq!(archive.accounts().unwrap().len(), 5);
    let events = archive.events().unwrap();
    let proxy = events
        .iter()
        .find(|event| event.model == "proxy-model")
        .unwrap();
    assert_eq!(proxy.usage.unsplit, 15);
    assert!(proxy.route.is_empty());
    assert_eq!(
        events.iter().map(|event| event.usage.total()).sum::<u64>(),
        276
    );
    assert_eq!(archive.quotas().unwrap()[0].used_percent, 91.0);
    assert_eq!(archive.quotas().unwrap()[1].used_percent, 10.0);
    assert_eq!(
        archive.copies().unwrap(),
        vec![(
            "claude:~/.claude-mirror".into(),
            "claude:~/.claude".into(),
            2
        )]
    );
    let warm = scan(&mut peer, &found.accounts, &paths, 1_795_600_001.0).unwrap();
    assert_eq!(warm.bytes_read, 0);
    assert_eq!(warm.events_changed, 0);

    let mut append = OpenOptions::new()
        .append(true)
        .open(home.join(transcript_path))
        .unwrap();
    let full = transcript(24, "third", 11);
    let mid = full.len() / 2;
    append.write_all(&full.as_bytes()[..mid]).unwrap();
    assert_eq!(
        scan(&mut peer, &found.accounts, &paths, 1_795_600_002.0)
            .unwrap()
            .bytes_read,
        0
    );
    append.write_all(&full.as_bytes()[mid..]).unwrap();
    let consumed = scan(&mut archive, &found.accounts, &paths, 1_795_600_003.0).unwrap();
    assert_eq!(consumed.bytes_read, full.len() as u64);
    assert!(
        peer.events()
            .unwrap()
            .iter()
            .any(|e| e.key == "claude:third:req_third")
    );

    write(
        home,
        transcript_path,
        format!(
            "{}{}{}{}",
            transcript(24, "new", 30),
            transcript(24, "larger", 45),
            transcript(24, "read", 90),
            transcript(24, "fourth", 14)
        ),
    );
    let rerun = scan(&mut peer, &found.accounts, &paths, 1_795_600_004.0).unwrap();
    assert!(rerun.bytes_read > 300);
    assert!(
        archive
            .events()
            .unwrap()
            .iter()
            .any(|e| e.key == "claude:new:req_new")
    );
    assert!(
        archive
            .events()
            .unwrap()
            .iter()
            .any(|e| e.key == "claude:first:req_first")
    );
    write(home, ".claude/stats-cache.json", "bad");
    assert_eq!(
        scan(&mut archive, &found.accounts, &paths, 1_795_600_005.0)
            .unwrap()
            .problems
            .len(),
        2
    );
    fs::remove_dir_all(home.join(".claude/projects")).unwrap();
    assert!(
        Archive::open(Some(&file))
            .unwrap()
            .events()
            .unwrap()
            .iter()
            .any(|e| e.usage.unsplit > 0)
    );
    let raw = fs::read(file).unwrap();
    assert!(
        !raw.windows(b"private fixture text".len())
            .any(|bytes| bytes == b"private fixture text")
    );
}

#[test]
fn migrates_version_one_and_protects_future_or_invalid_archives() {
    let temp = tempdir().unwrap();
    let file = temp.path().join("old.sqlite");
    let raw = Connection::open(&file).unwrap();
    raw.execute_batch(include_str!("../src/schema.sql"))
        .unwrap();
    raw.execute_batch("INSERT INTO meta VALUES ('schema','1');
        ALTER TABLE events RENAME COLUMN route TO backend; ALTER TABLE events DROP COLUMN cache_write_1h;
        INSERT INTO events VALUES ('claude:claude:~/legacy:msg:req','1795000000','claude','claude:~/legacy','model','proxy','path','session',5,0,0,6,0,0);
        INSERT INTO events VALUES ('codex:codex:~/legacy:thread:20','1795000000','codex','codex:~/legacy','model','openai','path','thread',5,0,0,6,0,0);
        INSERT INTO events VALUES ('codex:codex:~/legacy:thread:10','1795000001','codex','codex:~/legacy','model','openai','path','thread',5,0,0,6,0,0);
        INSERT INTO events VALUES ('codex:custom','1795000002','codex','codex:~/legacy','model','openai','path','thread',5,0,0,6,0,0);").unwrap();
    let mut archive = Archive::open(Some(&file)).unwrap();
    let data = archive.events().unwrap();
    assert_eq!(data[0].key, "claude:msg:req");
    assert!(data[0].route.is_empty());
    assert_eq!(data[2].key, "codex:thread:10:r1");
    assert_eq!(data[2].usage.total(), 11);
    raw.execute("DELETE FROM meta WHERE key='schema'", [])
        .unwrap();
    let paths = Paths::new(temp.path().into(), &Env::new());
    scan(&mut archive, &[], &paths, 0.0).unwrap();
    assert_eq!(archive.events().unwrap().len(), data.len());
    raw.execute("INSERT INTO meta VALUES ('schema','7')", [])
        .unwrap();
    raw.execute("UPDATE events SET ts=1e20 WHERE tool='claude'", [])
        .unwrap();
    assert!(
        archive
            .events()
            .err()
            .unwrap()
            .to_string()
            .contains("timestamp")
    );
    raw.execute(
        "UPDATE events SET ts=1795000000, tool='broken' WHERE tool='claude'",
        [],
    )
    .unwrap();
    assert!(
        archive
            .events()
            .err()
            .unwrap()
            .to_string()
            .contains("unknown archive tool")
    );
    for version in ["9", "0", "invalid"] {
        raw.execute(
            "UPDATE meta SET value=?1 WHERE key='schema'",
            params![version],
        )
        .unwrap();
        assert!(Archive::open(Some(&file)).is_err());
        let paths = Paths::new(temp.path().into(), &Env::new());
        assert!(scan(&mut archive, &[], &paths, 0.0).is_err());
    }
    raw.execute_batch(
        "DELETE FROM meta WHERE key='writer'; UPDATE meta SET value='9' WHERE key='schema';",
    )
    .unwrap();
    let error = Archive::open(Some(&file)).err().unwrap();
    assert!(error.to_string().contains("written by a newer tokenusage2"));
    fs::write(temp.path().join("corrupt"), "not a database").unwrap();
    assert!(Archive::open(Some(&temp.path().join("corrupt"))).is_err());
    assert!(Archive::open(None).unwrap().events().unwrap().is_empty());
}

#[test]
fn opens_a_relative_archive_and_reports_uncreatable_paths() {
    let relative = tempfile::NamedTempFile::new_in(".")
        .unwrap()
        .into_temp_path();
    let basename = Path::new(relative.file_name().unwrap());
    let archive = Archive::open(Some(basename)).unwrap();
    assert!(archive.events().unwrap().is_empty());

    let temp = tempdir().unwrap();
    let home = temp.path();
    // The parent is usable but a single path component of this length cannot
    // be created by the filesystem.
    let invalid = home.join("x".repeat(8192));
    let error = Archive::open(Some(&invalid)).err().unwrap();
    assert!(error.to_string().contains("cannot be opened"));
}

#[test]
fn later_migrations_keep_columns_and_already_current_checkpoints() {
    for version in [2, 6] {
        let temp = tempdir().unwrap();
        let file = temp.path().join("old.sqlite");
        let raw = Connection::open(&file).unwrap();
        raw.execute_batch(include_str!("../src/schema.sql"))
            .unwrap();
        raw.execute(
            "INSERT INTO meta VALUES ('schema',?1)",
            [version.to_string()],
        )
        .unwrap();
        raw.execute_batch(
            "INSERT INTO events VALUES ('claude:msg:req',1795000000,'claude','claude:~/.claude','model','proxy','path','session',5,0,6,0,0,0,6);
             INSERT INTO events VALUES ('codex:thread:20',1795000000,'codex','codex:~/.codex','model','openai','path','thread',5,0,0,6,0,0,0);
             INSERT INTO events VALUES ('codex:thread:10',1795000001,'codex','codex:~/.codex','model','openai','path','thread',5,0,0,6,0,0,0);
             INSERT INTO files VALUES ('claude.jsonl','claude:~/.claude',1,20,1,20,'{}');
             INSERT INTO files VALUES ('codex.jsonl','codex:~/.codex',1,20,1,20,'{}');"
        ).unwrap();
        let archive = Archive::open(Some(&file)).unwrap();
        let events = archive.events().unwrap();
        assert_eq!(events[0].usage.cache_write_1h, 6);
        assert_eq!(events[0].route, if version == 2 { "" } else { "proxy" });
        assert_eq!(events[2].key, "codex:thread:10:r1");
        let remaining: Option<String> = raw
            .query_row("SELECT group_concat(path) FROM files", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            remaining.as_deref(),
            (version == 6).then_some("claude.jsonl")
        );
    }
}

#[test]
fn moves_duplicate_ownership_to_the_most_complete_transcript() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let paths = Paths::new(home.into(), &Env::new());
    for (account, tokens) in [(".claude", 10), (".claude-copy", 8), (".claude-later", 9)] {
        write(
            home,
            &format!("{account}/projects/mock/log.jsonl"),
            transcript(23, "shared", tokens),
        );
    }
    let found = discover(&paths, &Env::new(), &Config::default(), &home.join("proc"));
    let file = home.join("archive.sqlite");
    let mut archive = Archive::open(Some(&file)).unwrap();
    assert_eq!(
        scan(&mut archive, &found.accounts, &paths, 1_798_900_000.0)
            .unwrap()
            .events_changed,
        1
    );
    assert_eq!(archive.events().unwrap()[0].account, "claude:~/.claude");
    assert_eq!(archive.copies().unwrap().len(), 2);
    write(
        home,
        ".claude-later/projects/mock/log.jsonl",
        transcript(23, "shared", 25),
    );
    assert_eq!(
        scan(&mut archive, &found.accounts, &paths, 1_798_900_001.0)
            .unwrap()
            .events_changed,
        1
    );
    let events = archive.events().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].usage.total(), 25);
    assert_eq!(events[0].account, "claude:~/.claude-later");
    let raw = Connection::open(&file).unwrap();
    let copy_count: usize = raw
        .query_row(
            "SELECT count(*) FROM copies WHERE key=?1 AND owner=?2 AND account<>owner",
            params![events[0].key, events[0].account],
            |row| row.get(0),
        )
        .unwrap();
    let total_copies: usize = raw
        .query_row("SELECT count(*) FROM copies", [], |row| row.get(0))
        .unwrap();
    assert_eq!((copy_count, total_copies), (2, 2));
}

#[test]
fn rejects_agent_databases_and_merges_legacy_account_spellings() {
    let scratch = tempdir().unwrap();
    let home = scratch.path();
    let source = home.join("source");
    fs::create_dir(&source).unwrap();
    let database = source.join("opencode.db");
    let foreign = Connection::open(&database).unwrap();
    foreign
        .execute_batch("CREATE TABLE message(id TEXT,time_updated,data);")
        .unwrap();
    assert!(
        Archive::open(Some(&database))
            .err()
            .unwrap()
            .to_string()
            .contains("different SQLite")
    );
    let count: u64 = foreign
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='meta'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);

    let file = home.join("test.sqlite");
    let mut archive = Archive::open(Some(&file)).unwrap();
    let other = Connection::open(&file).unwrap();
    let paths = Paths::new(home.into(), &Env::new());
    let mut config = Config::default();
    config
        .discovery
        .opencode_dbs
        .push("~/source/opencode.db".into());
    let found = discover(&paths, &Env::new(), &config, &home.join("proc"));
    let new = &found.accounts[0].id;
    let old = "opencode:~/spelling";
    other
        .execute(
            "INSERT INTO accounts VALUES (?1,'opencode','opencode',?2,NULL,NULL,100)",
            params![old, database.to_str().unwrap()],
        )
        .unwrap();
    other.execute(
        "INSERT INTO accounts VALUES ('opencode:retired','opencode','retired',?1,NULL,NULL,100)",
        [home.join("removed.db").to_str().unwrap()],
    ).unwrap();
    other.execute("INSERT INTO events VALUES (?1,1795520000,'opencode',?2,'model','local','project','session',45,0,0,0,0,0,0)",params![format!("opencode:{old}:message"),old]).unwrap();
    other.execute("INSERT INTO events VALUES (?1,1795520000,'opencode',?2,'model','local','project','session',20,0,0,0,0,0,0)",params![format!("opencode:{new}:message"),new]).unwrap();
    assert!(scan(&mut archive, &found.accounts, &paths, 1_798_900_000.0).is_ok());
    let events = archive.events().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].key, format!("opencode:{new}:message"));
    assert_eq!(events[0].account, *new);
    assert_eq!(events[0].usage.total(), 45);
    let accounts = archive.accounts().unwrap();
    assert_eq!(accounts.len(), 2);
    assert!(
        accounts
            .iter()
            .any(|account| account.id == "opencode:retired")
    );
}

#[test]
fn codex_checkpoint_survives_touches_and_recovers_after_corruption_or_truncation() {
    use std::time::{Duration, UNIX_EPOCH};

    let home = tempdir().unwrap();
    let paths = Paths::new(home.path().into(), &Env::new());
    let path = paths.home.join(".codex/sessions/rollout-local.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let line = |total, input| {
        format!(
            "{}\n",
            json!({"type":"event_msg","timestamp":"2026-11-24T11:00:00Z","payload":{
                "type":"token_count","info":{
                    "last_token_usage":{"input_tokens":input},
                    "total_token_usage":{"total_tokens":total}
                }
            }})
        )
    };
    let first = line(12, 12);
    fs::write(&path, &first).unwrap();
    let found = discover(
        &paths,
        &Env::new(),
        &Config::default(),
        &paths.home.join("proc"),
    );
    let file = paths.home.join("archive.sqlite");
    let mut archive = Archive::open(Some(&file)).unwrap();
    let raw = Connection::open(&file).unwrap();
    let read = |archive: &mut Archive| {
        scan(archive, &found.accounts, &paths, 1_798_900_000.0)
            .unwrap()
            .bytes_read
    };

    assert_eq!(read(&mut archive), first.len() as u64);
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_750_000_000))
        .unwrap();
    assert_eq!(read(&mut archive), 0);
    raw.execute("UPDATE files SET ctx='{'", []).unwrap();
    let second = line(23, 11);
    fs::write(&path, format!("{first}{second}")).unwrap();
    assert_eq!(read(&mut archive), (first.len() + second.len()) as u64);
    let third = line(3, 3);
    fs::write(&path, &third).unwrap();
    assert_eq!(read(&mut archive), third.len() as u64);
    let keys: std::collections::BTreeSet<_> = archive
        .events()
        .unwrap()
        .into_iter()
        .map(|event| event.key)
        .collect();
    assert_eq!(
        keys,
        [
            "codex:rollout-local:12".into(),
            "codex:rollout-local:23".into(),
            "codex:rollout-local:3".into()
        ]
        .into()
    );
    #[cfg(unix)]
    {
        let replacement = path.with_extension("tmp");
        let fourth = line(5, 5);
        fs::write(&replacement, &fourth).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert_eq!(read(&mut archive), fourth.len() as u64);
        assert!(
            archive
                .events()
                .unwrap()
                .iter()
                .any(|event| event.key == "codex:rollout-local:5")
        );
    }
}

#[test]
fn one_custom_claude_home_reads_quotas_and_preserves_a_newer_cache_import() {
    let home = tempdir().unwrap();
    let paths = Paths::new(home.path().into(), &Env::new());
    fs::create_dir_all(paths.home.join(".claude-custom/projects")).unwrap();
    write(&paths.home, ".claude-custom/stats-cache.json", "{}");
    write(
        &paths.home,
        ".local/state/bar/quota/claude.json",
        r#"{"updated_at":43,"five_hour":{"used_percentage":91}}"#,
    );
    let found = discover(
        &paths,
        &Env::new(),
        &Config::default(),
        &paths.home.join("proc"),
    );
    let file = paths.home.join("archive.sqlite");
    let mut archive = Archive::open(Some(&file)).unwrap();
    let raw = Connection::open(&file).unwrap();
    let key = format!("statscache:{}", found.accounts[0].id);
    raw.execute("INSERT INTO meta VALUES (?1,'v5:fixture')", [&key])
        .unwrap();
    let report = scan(&mut archive, &found.accounts, &paths, 1_798_900_000.0).unwrap();
    assert_eq!(report.events_changed, 0);
    assert_eq!(archive.quotas().unwrap()[0].used_percent, 91.0);
    let saved: String = raw
        .query_row("SELECT value FROM meta WHERE key=?1", [&key], |r| r.get(0))
        .unwrap();
    assert_eq!(saved, "v5:fixture");
}
