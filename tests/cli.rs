// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::process::Command;

#[test]
fn reports_package_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_tokenusage2"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!("tokenusage2 ", env!("CARGO_PKG_VERSION"), "\n")
    );
}

fn run(args: &[&str]) -> std::process::Output {
    run_with_env(args, &[])
}

fn run_with_env(args: &[&str], environment: &[(&str, &str)]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tokenusage2"));
    command
        .env_clear()
        .envs(environment.iter().copied())
        .args(args);
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    command.output().unwrap()
}

#[test]
fn no_color_selects_a_plain_default_theme() {
    let args = [
        "--demo", "--once", "--color", "always", "--width", "80", "--height", "28",
    ];
    let styled = output(&args);
    assert!(styled.contains('\x1b'));

    let plain = run_with_env(&args, &[("NO_COLOR", "1")]);
    assert!(plain.status.success());
    let plain = String::from_utf8(plain.stdout).unwrap();
    assert!(plain.contains("Timeline"));
    assert!(!plain.contains('\x1b'));
}

fn output(args: &[&str]) -> String {
    let result = run(args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn exercises_modes_and_arguments() {
    for flags in [
        vec!["--once", "--json"],
        vec!["--interval", "NaN"],
        vec!["--interval", "-2"],
        vec!["--width", "0"],
        vec!["--height", "0"],
        vec!["--tz", "bad/zone"],
        vec!["--account", "nonexistent", "--json"],
        vec![],
        vec!["--provider-status", "--no-provider-status"],
    ] {
        let arguments = [vec!["--demo"], flags].concat();
        assert_eq!(run(&arguments).status.code(), Some(2), "{arguments:?}");
    }
    let one = output(&[
        "--demo", "--once", "--theme", "midnight", "--color", "always", "--width", "72",
        "--height", "30", "--period", "week", "--group", "backend", "--metric", "fresh",
    ]);
    assert!(one.contains("\x1b["));
    assert!(one.contains("Timeline · week · backend · fresh"));
    assert!(one.lines().count() == 30);
    assert!(
        !output(&["--demo", "--once", "--theme", "plain", "--color", "never"]).contains('\x1b')
    );
    let data: serde_json::Value = serde_json::from_str(&output(&[
        "--demo",
        "--json",
        "--redact",
        "--tz",
        "Europe/Berlin",
        "--breakdown",
        "session",
        "--account",
        "codex",
    ]))
    .unwrap();
    assert_eq!(data["accounts"][0]["identity"], "c…@e….test");
    assert_eq!(data["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(data["rate"]["window_seconds"], 300);
    assert!(data["totals"]["all"]["total"].as_u64().unwrap() > 0);
    assert_eq!(data["breakdown"]["by"], "session");
    assert!(data["breakdown"]["rows"].is_array());
    let csv = output(&[
        "--demo", "--csv", "--period", "month", "--group", "project", "--metric", "cost",
    ]);
    assert!(csv.starts_with("period,bucket_start,bucket,group_by,group,calls,input,cache_read"));
    assert!(csv.contains(",project,tokenRustage,"));
    assert!(output(&["--demo", "--doctor", "--redact"]).contains("c…@e….test"));
}

#[test]
fn scans_real_files_and_opens_archive_after_the_source_disappears() {
    use std::fs;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude/projects/example");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.jsonl"), concat!(
        r#"{"type":"assistant","timestamp":"2026-03-29T01:00:00Z","requestId":"req_x","message":{"id":"m","model":"claude-sonnet-4-6","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":15,"cache_creation_input_tokens":4,"cache_creation":{"ephemeral_1h_input_tokens":2}}}}"#, "\n",
        r#"{"type":"assistant","timestamp":"9998-12-30T01:00:00Z","requestId":"req_future","message":{"id":"future","model":"claude-sonnet-4-6","usage":{"input_tokens":1000}}}"#, "\n",
        r#"{"usage":"#, "\n")).unwrap();
    let home_arg = home.path().to_str().unwrap();
    let account = "claude:~/.claude";
    let data: serde_json::Value = serde_json::from_str(&output(&[
        "--home",
        home_arg,
        "--json",
        "--account",
        account,
        "--group",
        "tool",
        "--breakdown",
        "account",
    ]))
    .unwrap();
    assert_eq!(data["totals"]["all"]["total"], 34);
    assert_eq!(data["totals"]["today"]["total"], 0);
    assert!(
        data["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["groups"]["claude"]["total"] == 34)
    );
    let diag = output(&[
        "--home",
        home_arg,
        "--no-archive",
        "--tz",
        "UTC",
        "--doctor",
    ]);
    assert!(diag.contains("Archive: in memory"));
    assert!(diag.contains("malformed records skipped"));
    fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    let data: serde_json::Value = serde_json::from_str(&output(&[
        "--home",
        home_arg,
        "--json",
        "--account",
        account,
    ]))
    .unwrap();
    assert_eq!(data["accounts"][0]["id"], account);
    assert_eq!(data["accounts"][0]["archived"], true);
    assert_eq!(data["totals"]["all"]["total"], 34);
    assert!(output(&["--home", home_arg, "--doctor"]).contains("archive"));
    assert_eq!(
        run(&["--home", home_arg, "--json", "--config", "missing"])
            .status
            .code(),
        Some(2)
    );
}

#[cfg(unix)]
#[test]
fn interactive_dashboard_with_a_real_terminal() {
    let output = Command::new("python3")
        .args([
            "scripts/terminal_test.py",
            env!("CARGO_BIN_EXE_tokenusage2"),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
