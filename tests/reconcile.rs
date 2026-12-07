// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;

use rusqlite::Connection;
use tokenrustage::demo;
use tokenrustage::discovery::{Env, Paths};
use tokenrustage::reconcile::summary;
use tokenrustage::records::{Tool, Usage};

#[test]
fn native_totals_scope_excludes_pre_compaction_increments() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path();
    let paths = Paths::new(home.into(), &Env::new());
    let mut demo = demo::dataset(1_798_900_000.0);
    let account = demo
        .accounts
        .iter_mut()
        .find(|row| row.tool == Tool::Codex)
        .unwrap();
    account.home = home.to_path_buf();
    let mut fixture = demo
        .events
        .iter()
        .find(|event| event.account == account.id)
        .unwrap()
        .clone();
    fixture.session = "test".into();
    fixture.key = "codex:test:80".into();
    let mut next = fixture.clone();
    next.key = "codex:test:50:r1".into();
    let total = next.usage.total();
    assert!(
        summary(
            account,
            std::slice::from_ref(&fixture),
            None,
            &paths,
            &Env::new()
        )
        .is_none()
    );
    let code = home.join("code");
    fs::create_dir(&code).unwrap();
    fs::write(home.join("config.toml"), r#"sqlite_home = "~/code""#).unwrap();
    fs::write(code.join("state_old.sqlite"), "").unwrap();
    fs::write(code.join("unrelated.txt"), "").unwrap();
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        fs::write(code.join(OsStr::from_bytes(b"state_\xff.sqlite")), "").unwrap();
    }
    assert!(summary(account, &[fixture.clone()], None, &paths, &Env::new()).is_none());
    let conn = Connection::open(code.join("state_0.sqlite")).unwrap();
    conn.execute_batch("CREATE TABLE threads(id TEXT, tokens_used INTEGER);")
        .unwrap();
    conn.execute(
        "INSERT INTO threads VALUES ('test',?1),('other',987654),('null',null),('invalid',-1)",
        [total],
    )
    .unwrap();
    let current_only = summary(
        account,
        std::slice::from_ref(&next),
        None,
        &paths,
        &Env::new(),
    )
    .unwrap();
    assert!(current_only.contains("(+0.0%)"));
    assert!(!current_only.contains("before compaction"));
    let report = summary(account, &[fixture, next], None, &paths, &Env::new()).unwrap();
    assert!(report.contains("threads.tokens_used"));
    assert!(report.contains("(+0.0%)"));
    assert!(report.contains("before compaction"));
}

#[test]
fn summarizes_claude_stats_cache_only_with_retained_data() {
    let mut source = demo::dataset(1_798_900_000.0);
    let account = &source.accounts[0];
    let mut retained = source
        .events
        .iter()
        .find(|event| event.account == account.id)
        .unwrap()
        .clone();
    retained.usage = Usage {
        unsplit: 437,
        ..Usage::default()
    };
    source.events.push(retained);
    let env = Env::new();
    let paths = Paths::new("/fake".into(), &env);
    assert!(summary(account, &[], None, &paths, &env).is_none());
    for (scale, message) in [
        (Some("0.5:2"), "2 days"),
        (Some("0.5:1"), "1 day"),
        (Some("1:0"), "no whole day"),
    ] {
        let report = summary(account, &source.events, scale, &paths, &env).unwrap();
        assert!(report.contains("437 retained daily totals"));
        assert!(report.contains(message));
    }
}
