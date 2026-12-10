// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;

use tokenrustage::backend::{endpoint_label, launchers};
use tokenrustage::demo;
use tokenrustage::discovery::Config;
use tokenrustage::pricing::Pricing;
use tokenrustage::projects::Projects;

#[test]
fn malformed_prices_identify_the_configured_pattern() {
    let mut config = Config::default();
    config
        .prices
        .insert("sample*".into(), toml::Value::Boolean(false));
    let error = Pricing::from_config(&config).err().unwrap();
    assert_eq!(error.to_string(), "prices.sample*");
}

#[test]
fn pricing_rejects_nonfinite_rates() {
    for rate in ["inf", "-inf", "nan"] {
        let config: Config =
            toml::from_str(&format!("[prices.example]\ninput = {rate}\noutput = 1.0")).unwrap();
        let error = Pricing::from_config(&config).err().unwrap();
        assert_eq!(
            error.to_string(),
            "prices.example must contain finite nonnegative rates"
        );
    }
}

#[test]
fn unmatched_or_empty_backend_override_keeps_the_discovered_route() {
    let config: Config =
        toml::from_str("[backends]\n\"claude-*\" = \"custom\"\n\"gpt-*\" = \"\"").unwrap();
    let pricing = Pricing::from_config(&config).unwrap();
    let mut event = demo::dataset(1_798_900_000.0).events.remove(0);
    event.model = "gpt-example".into();
    event.route = "openai".into();
    assert_eq!(pricing.backend(&event), "openai");
    event.model = "claude-example".into();
    assert_eq!(pricing.backend(&event), "custom");
}

#[test]
fn shell_launchers_drop_empty_and_unresolved_model_names() {
    let hints = launchers(
        r#"ANTHROPIC_BASE_URL=https://backup.example ANTHROPIC_MODEL="$MISSING" claude --model="" --model=known"#,
        ".bashrc",
    );
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].label, "backup.example");
    assert_eq!(
        hints[0]
            .models
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["known"]
    );
}

#[test]
fn shell_launchers_report_only_host_and_model_metadata() {
    let source = r#"
# ANTHROPIC_BASE_URL=https://ignored.example
agent() {
    local bridge="http://user:secret@box.example:11434/shh?query=secret"
    ANTHROPIC_BASE_URL="$bridge" ANTHROPIC_MODEL='project-model' claude --model=other
}
function second() { ANTHROPIC_BASE_URL=proxy.example:8080 claude --model 'project-model'; }
alias helper='ANTHROPIC_BASE_URL=http://gateway.example claude --model extra'
ANTHROPIC_BASE_URL="$UNKNOWN" claude --model missing
"#;
    let hints = launchers(source, ".zshrc");
    assert_eq!(hints.len(), 3);
    assert_eq!(hints[0].label, "ollama@box.example");
    assert!(hints[0].models.contains("other"));
    assert_eq!(hints[2].label, "gateway.example");
    assert_eq!(endpoint_label("http:///"), None);
    assert_eq!(endpoint_label(":443"), None);
    assert_eq!(
        endpoint_label("example.invalid:8000"),
        Some("example.invalid:8000".into())
    );
    assert_eq!(endpoint_label("$FROM_ENV"), None);
    assert!(!format!("{hints:?}").contains("secret"));
    let mut pricing = Pricing::default();
    pricing.set_hints(&hints);
    let mut event = demo::dataset(1_798_900_000.0)
        .events
        .into_iter()
        .find(|e| e.tool.name() == "claude")
        .unwrap();
    event.route.clear();
    event.model = "project-model".into();
    assert_eq!(
        pricing.backend(&event),
        "multiple endpoints (ollama@box.example / proxy.example:8080)"
    );
    assert_eq!(pricing.estimate(&event), None);
    event.model = "extra".into();
    assert_eq!(pricing.backend(&event), "gateway.example");
    event.route = "anthropic".into();
    assert_eq!(pricing.backend(&event), "anthropic");
}

#[test]
fn recovers_an_existing_scratch_project_without_git_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("working-dir");
    fs::create_dir(&source).unwrap();
    let encoded = format!(
        "-{}",
        source
            .to_string_lossy()
            .trim_start_matches('/')
            .replace(['/', '\\'], "-")
    );
    let scratch = temp
        .path()
        .join("claude-20")
        .join(encoded)
        .join("session/scratchpad");
    let raw = scratch.to_str().unwrap();
    let projects = Projects::new(
        [source.to_str().unwrap(), raw],
        &temp.path().join("different-scratch-root"),
    );
    // On Windows a drive prefix is part of the scratch key, as it is in the source path.
    assert_eq!(projects.label(raw), "working-dir");
}

#[test]
fn collapses_worktrees_disambiguates_names_and_recovers_scratch_projects() {
    let temp = tempfile::tempdir().unwrap();
    let left = temp.path().join("alpha/project");
    let right = temp.path().join("beta/project");
    fs::create_dir_all(left.join("src/nested")).unwrap();
    fs::create_dir_all(&right).unwrap();
    fs::create_dir(left.join(".git")).unwrap();
    fs::write(right.join(".git"), "gitdir: /example/.git").unwrap();
    let nested = left.join("src/nested");
    let encoded = format!(
        "-{}",
        left.to_string_lossy()
            .trim_start_matches('/')
            .replace(['/', '\\'], "-")
    );
    let scratch = temp
        .path()
        .join("claude-12")
        .join(encoded)
        .join("session")
        .join("scratchpad/subdir");
    let other = temp.path().join("random/place");
    let paths = [nested, right, scratch, other];
    let refs = paths
        .iter()
        .map(|path| path.to_str().unwrap())
        .collect::<Vec<_>>();
    let projects = Projects::new(
        refs.iter()
            .copied()
            .chain(["", "(retained daily total)", "plain/path"]),
        temp.path(),
    );
    assert_eq!(projects.label(refs[0]), "alpha/project");
    assert_eq!(projects.label(refs[1]), "beta/project");
    assert_eq!(projects.label(refs[2]), "alpha/project");
    assert_eq!(projects.label(refs[3]), "(temporary)");
    assert_eq!(projects.label(""), "(unknown)");
    assert_eq!(
        projects.label("(retained daily total)"),
        "(retained daily total)"
    );
    assert_eq!(projects.label("plain/path"), "path");
    assert_eq!(projects.label("unseen"), "unseen");
}
