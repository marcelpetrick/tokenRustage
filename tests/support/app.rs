// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::backend::Hint;

fn status(endpoint: crate::provider::Endpoint, _: Duration) -> crate::provider::Status {
    crate::provider::parse(
        endpoint,
        &serde_json::json!({
            "components": endpoint.components.map(|name| serde_json::json!({"name": name, "status": "operational"})),
        }),
        1_798_900_000.0,
    )
}

#[test]
fn diagnostics_report_provider_status_and_account_provenance() {
    let args = Args::parse_from(["tokenusage2", "--demo", "--doctor"]);
    let mut runtime = Runtime::load(&args, Env::new(), 1_798_900_000.0).unwrap();
    runtime.providers = Monitor::new(
        true,
        Duration::from_secs(30),
        Duration::from_secs(2),
        status,
    );
    runtime.providers.wait();
    let quota = &mut runtime.data.quotas[0];
    quota.observed_at = 0.0;
    runtime
        .duplicates
        .push((quota.account.clone(), "original".into(), 2));
    runtime.found.hints.push(Hint {
        launcher: "custom".into(),
        source: "fixture".into(),
        label: "host.example".into(),
        models: ["example-model".into()].into(),
    });

    let report = runtime.doctor(&View::default()).join("\n");
    assert!(report.contains("Claude operational · all tracked components operational"));
    assert!(report.contains("· observed unknown"));
    assert!(report.contains("2 copied records counted under original"));
    assert!(report.contains("custom · host.example · example-model · fixture"));
    assert!(!report.contains("malformed records skipped"));
    runtime.report.errors = 3;
    let report = runtime.doctor(&View::default()).join("\n");
    assert!(report.contains("3 malformed records skipped"));
}

#[test]
fn json_includes_provider_state_and_propagates_output_errors() {
    let args = Args::parse_from(["tokenusage2", "--demo", "--json", "--color", "never"]);
    assert!(format!("{args:?}").contains("color: never"));
    let now = 1_798_900_000.0;
    let runtime = Runtime::load(&args, Env::new(), now).unwrap();
    let view = View::default();
    let snapshot = runtime.data.snapshot(
        &view,
        now,
        &TimeZone::UTC,
        Some(1),
        &runtime.pricing,
        &runtime.config.alerts,
    );
    let statuses = [status(crate::provider::ENDPOINTS[0], Duration::ZERO)];
    let mut bytes = Vec::new();
    write_json(&mut bytes, &snapshot, &view, &statuses).unwrap();
    let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["provider_status"][0]["health"], "operational");
    assert_eq!(bytes.last(), Some(&b'\n'));
    for capacity in [0, bytes.len() - 1] {
        let mut output = vec![0; capacity];
        assert!(write_json(output.as_mut_slice(), &snapshot, &view, &statuses).is_err());
    }
}

#[test]
fn respects_tz_environment_and_falls_back_when_the_file_is_missing() {
    let env = |name: &str| Env::from([("TZ".into(), name.into())]);
    assert_eq!(
        timezone(None, &env(":Europe/Berlin")).unwrap().iana_name(),
        Some("Europe/Berlin"),
    );
    assert_eq!(
        timezone(None, &env("/missing/tokenrustage-zoneinfo")).unwrap(),
        timezone(None, &Env::new()).unwrap(),
    );
}

#[test]
fn provider_polling_is_opt_in_and_skipped_for_csv() {
    let mut config = Config::default();
    for (flags, configured, expected) in [
        (vec!["--doctor"], false, false),
        (vec!["--doctor"], true, true),
        (vec!["--doctor", "--no-provider-status"], true, false),
        (vec!["--doctor", "--provider-status"], false, true),
        (vec!["--csv", "--provider-status"], false, false),
    ] {
        config.provider_status.enabled = configured;
        let args = Args::parse_from([vec!["tokenusage2"], flags].concat());
        assert_eq!(provider_status_enabled(&args, &config), expected);
    }
}

#[test]
fn no_redact_overrides_the_saved_view() {
    let mut view = View {
        redact: true,
        ..View::default()
    };
    let args = Args::parse_from(["tokenusage2", "--no-redact"]);
    apply_flags(&mut view, &args, &View::default());
    assert!(!view.redact);
}

#[test]
fn unknown_account_diagnostics_handle_empty_discovery() {
    assert_eq!(account_names(&[]), "none");
    let known = demo::dataset(1_798_900_000.0).accounts;
    let names = account_names(&known);
    assert!(names.contains("claude"));
    assert!(names.contains(", codex"));
}
