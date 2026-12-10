// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::path::Path;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use tempfile::tempdir;
use tokenrustage::discovery::{Env, Paths, discover, expand, load_config};
use tokenrustage::records::Tool;

fn file(home: &Path, path: &str, body: impl AsRef<[u8]>) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

#[test]
fn discovery_precedence_identities_and_processes() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let env = Env::from([
        (
            "XDG_CONFIG_HOME".into(),
            home.join("config").display().to_string(),
        ),
        ("CODEX_HOME".into(), "~/codex-env".into()),
    ]);
    let paths = Paths::new(home.into(), &env);
    for dir in [
        ".claude/projects",
        "config/claude/projects",
        ".claude-extra/projects",
        ".codex/sessions",
        ".codex-ignore/sessions",
        "codex-env/sessions",
        "custom/sessions",
        "private/sessions",
        "fish-code/sessions",
    ] {
        fs::create_dir_all(home.join(dir)).unwrap();
    }
    file(home, ".local/share/opencode/opencode.db", "");
    file(home, "extra.db", "");
    file(
        home,
        ".claude.json",
        r#"{"oauthAccount":{"emailAddress":"sample@example.test","userRateLimitTier":"default_claude_max_20x"}}"#,
    );
    file(
        home,
        "config/claude/.claude.json",
        r#"{"primaryApiKey":"secret-never-retained"}"#,
    );
    let claims = URL_SAFE_NO_PAD.encode(br#"{"email":"codex@example.test","https://api.openai.com/auth":{"chatgpt_plan_type":"plus"}}"#);
    file(
        home,
        ".codex/auth.json",
        format!(r#"{{"tokens":{{"id_token":"head.{claims}.signature"}}}}"#),
    );
    file(home, "codex-env/auth.json", r#"{"auth_mode":"api"}"#);
    file(
        home,
        ".zshrc",
        "# CODEX_HOME=/irrelevant\nmyagent() { CODEX_HOME=\"$HOME/custom\" codex; }",
    );
    file(
        home,
        ".config/fish/config.fish",
        "set -x CODEX_HOME ~/fish-code",
    );
    file(home, "proc/10/comm", "codex\n");
    file(
        home,
        "proc/10/environ",
        b"OTHER=never-copy\0CODEX_HOME=~/private\0",
    );
    file(home, "proc/12/comm", "claude\n");
    file(home, "proc/13/comm", "other\n");
    file(home, "proc/14/comm", "codex\n");
    file(
        home,
        "proc/14/cmdline",
        b"codex\0--model\0gpt-5.4\0app-server\0",
    );
    file(home, "proc/15/comm", "opencode\n");
    file(home, "proc/16/comm", "node\n");
    file(
        home,
        "proc/16/cmdline",
        b"node\0/usr/share/@anthropic-ai/claude-code/cli.js\0--model\0test-model\0chat\0",
    );
    file(
        home,
        "proc/16/environ",
        b"ANTHROPIC_BASE_URL=http://user:secret@127.0.0.1:11434\0",
    );
    file(home, "proc/17/comm", "claude\n");
    file(home, "proc/17/cmdline", b"claude\0--model=secondary\0");
    file(
        home,
        "proc/17/environ",
        b"ANTHROPIC_BASE_URL=http://localhost:5000\0",
    );
    file(home, "proc/18/comm", "node\n");
    file(home, "proc/18/cmdline", b"node\0example.js\0");
    file(home, "proc/20/cmdline", b"codex\0");
    file(home, "proc/19/comm", "claude\n");
    file(
        home,
        "proc/19/environ",
        b"CLAUDE_CONFIG_DIR=~/missing-live\0ANTHROPIC_BASE_URL=http://localhost:5001\0ANTHROPIC_MODEL=env-model\0",
    );

    fs::create_dir_all(home.join("proc/no-pid")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join(".codex"), home.join(".codex-alias")).unwrap();

    let config_file = home.join("config/tokenusage2/config.toml");
    file(
        home,
        "config/tokenusage2/config.toml",
        r#"
[discovery]
claude_homes = ["~/missing"]
codex_homes = ["~/.codex", "~/custom"]
opencode_dbs = ["~/extra.db"]
ignore = ["~/.codex-ignore"]
[labels]
"~/.codex" = "work"
"~/custom" = "work"
[alerts]
quota_percent = 93
[provider_status]
enabled = true
[backends]
"example*" = "local"
"#,
    );
    let cfg = load_config(None, &paths).unwrap();
    assert_eq!(cfg.alerts.quota_percent, 93.0);
    assert!(cfg.provider_status.enabled);
    let found = discover(&paths, &env, &cfg, &home.join("proc"));
    let get = |label: &str| found.accounts.iter().find(|a| a.label == label).unwrap();
    assert_eq!(get("work").origin, "config");
    assert_eq!(get("work").id, "codex:~/.codex");
    assert_eq!(get("work").identity.as_deref(), Some("codex@example.test"));
    assert_eq!(get("work").plan.as_deref(), Some("plus"));
    assert_eq!(get("work-2").home, home.join("custom"));
    assert!(get("fish-code").origin.starts_with("rc:"));
    assert_eq!(get("codex-env").identity.as_deref(), Some("API key"));
    assert_eq!(get("claude").plan.as_deref(), Some("max 20x"));
    assert_eq!(get("claude").running, 3);
    assert_eq!(get("opencode").running, 1);
    assert_eq!(get("work").running, 0);
    assert_eq!(found.hints.len(), 3);
    assert!(
        found
            .hints
            .iter()
            .any(|hint| hint.models.contains("env-model"))
    );
    assert_eq!(get("private").running, 1);
    assert_eq!(get("claude-xdg").identity.as_deref(), Some("API key"));
    assert_eq!(get("opencode-2").tool, Tool::Opencode);
    assert!(
        found
            .notes
            .iter()
            .any(|note| note.contains("ignored by config"))
    );
    assert!(
        found
            .notes
            .iter()
            .any(|note| note.contains("home without data"))
    );
    assert_eq!(
        found
            .accounts
            .iter()
            .filter(|a| a.id == "codex:~/.codex")
            .count(),
        1
    );
    file(home, "launcher.rc", "OTHER=1\nCODEX_HOME=~/fish-code\n");
    fs::write(
        &config_file,
        "[discovery]\nscan_home = false\nrc_files = ['~/launcher.rc']",
    )
    .unwrap();
    let cfg = load_config(Some(&config_file), &paths).unwrap();
    let found = discover(&paths, &env, &cfg, &home.join("empty-proc"));
    assert!(!found.accounts.iter().any(|a| a.label == "claude-extra"));
    assert!(
        found
            .accounts
            .iter()
            .any(|a| a.label == "fish-code" && a.origin == "rc:launcher.rc")
    );
    let missing = Paths::new(home.join("missing-home"), &Env::new());
    assert!(
        discover(&missing, &Env::new(), &cfg, &home.join("empty-proc"))
            .accounts
            .is_empty()
    );
}

#[test]
fn rejects_broken_config_and_expands_variables() {
    let temp = tempdir().unwrap();
    let env = Env::from([
        ("AGENT".into(), "agent".into()),
        ("XDG_DATA_HOME".into(), "".into()),
    ]);
    let paths = Paths::new(temp.path().into(), &env);
    assert_eq!(
        expand(" ${HOME}/$AGENT/$UNKNOWN ", &paths.home, &env),
        paths.home.join("agent/$UNKNOWN")
    );
    assert!(load_config(None, &paths).is_ok());
    let path = paths.home.join("explicit");
    assert!(load_config(Some(&path), &paths).is_err());
    for bad in [
        "[",
        "[alerts]\nburn_factor = -1",
        "[provider_status]\ntimeout_seconds = 20",
        "[backends]\nx = false",
    ] {
        fs::write(&path, bad).unwrap();
        assert!(load_config(Some(&path), &paths).is_err());
    }
}

#[test]
fn configuration_rejects_bad_thresholds_and_unreadable_files() {
    let scratch = tempdir().unwrap();
    let home = scratch.path();
    let paths = Paths::new(home.into(), &Env::new());
    let name = paths.config.join("tokenusage2/config.toml");
    fs::create_dir_all(&name).unwrap();
    assert!(
        load_config(None, &paths)
            .err()
            .unwrap()
            .to_string()
            .contains("config.toml")
    );
    fs::remove_dir(&name).unwrap();
    for (body, error) in [
        ("[alerts]\nquota_percent = 101", "thresholds"),
        ("[alerts]\nburn_factor = nan", "thresholds"),
        ("[provider_status]\nrefresh_seconds = 29", "timing"),
    ] {
        fs::write(&name, body).unwrap();
        assert!(
            load_config(None, &paths)
                .err()
                .unwrap()
                .to_string()
                .contains(error)
        );
    }
}

#[test]
fn bare_home_and_auth_only_codex_profiles_are_discovered() {
    let scratch = tempdir().unwrap();
    let home = scratch.path();
    file(home, "auth.json", r#"{"OPENAI_API_KEY":"fixture-key"}"#);
    let env = Env::from([("CODEX_HOME".into(), "~".into())]);
    let paths = Paths::new(home.into(), &env);
    assert_eq!(expand("~", home, &env), home);
    file(home, ".codex-not-a-directory", "");
    file(home, "proc/91/comm", "bun\n");
    file(
        home,
        "proc/91/cmdline",
        b"bun\0/example/@anthropic-ai/claude-code/cli.js\0chat\0",
    );
    file(
        home,
        "proc/91/environ",
        b"CLAUDE_CONFIG_DIR=~/missing-bun-home\0",
    );
    file(home, "proc/92/comm", "bun\n");
    file(home, "proc/92/cmdline", b"bun\0unrelated.js\0");
    let found = discover(&paths, &env, &Default::default(), &home.join("proc"));
    let codex = found
        .accounts
        .iter()
        .find(|account| account.tool == Tool::Codex)
        .unwrap();
    assert_eq!(
        codex.home.canonicalize().unwrap(),
        home.canonicalize().unwrap()
    );
    assert_eq!(codex.identity.as_deref(), Some("API key"));
    assert!(
        found
            .notes
            .iter()
            .any(|note| note.contains("missing-bun-home"))
    );
    assert!(!found.notes.iter().any(|note| note.contains("process 92")));
}
