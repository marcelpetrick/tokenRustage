// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use tokenrustage::demo;
use tokenrustage::discovery::{Alerts, Config};
use tokenrustage::pricing::Pricing;
use tokenrustage::records::{Event, Tool, Usage};
use tokenrustage::snapshot::{Group, Metric, Period, View, compact, iso, mask};

#[test]
fn metrics_buckets_exports_and_stale_quota() {
    let now = 1_798_900_000.0;
    let source = demo::dataset(now);
    let mut view = View {
        period: Period::Week,
        group: Group::Session,
        detail: Group::Account,
        metric: Metric::Output,
        cursor: 9,
        redact: true,
        ..View::default()
    };
    let snapshot = source.snapshot(
        &view,
        now + 6_000.0,
        chrono_tz::Europe::Berlin,
        Some(4),
        &Pricing::default(),
        &Alerts {
            quota_percent: 5.0,
            burn_factor: 0.0,
            burn_floor: 0.0,
            ..Alerts::default()
        },
    );
    let encoded = snapshot.json(&view, &[]);
    assert_eq!(encoded["accounts"][0]["running"], 1);
    assert_eq!(encoded["accounts"][0]["quotas"][0]["rolled"], true);
    assert_eq!(encoded["accounts"][3]["identity"], serde_json::Value::Null);
    assert_eq!(snapshot.selected, 0);
    assert!(
        snapshot
            .alerts
            .iter()
            .any(|(key, _)| key.starts_with("quota:"))
    );
    let mut csv = Vec::new();
    snapshot.write_csv(&view, &mut csv, true).unwrap();
    assert!(
        String::from_utf8(csv)
            .unwrap()
            .starts_with("bucket_start,bucket,breakdown_by,name,extra")
    );
    view.period = Period::Month;
    view.group = Group::Model;
    view.detail = Group::Project;
    view.metric = Metric::Total;
    view.cursor = 0;
    let snap = source.snapshot(
        &view,
        now,
        chrono_tz::UTC,
        None,
        &Pricing::default(),
        &Alerts {
            quota_percent: 100.0,
            burn_factor: 0.0,
            burn_floor: 0.0,
            ..Alerts::default()
        },
    );
    assert!(snap.alerts.iter().any(|(key, _)| key.starts_with("burn:")));
    assert_eq!(
        snap.buckets[snap.selected].total.value(Metric::Total),
        snap.totals.month.total as f64
    );
    assert!(snap.totals.all.value(Metric::Cost) > 0.0);
    assert_eq!(iso(None, chrono_tz::UTC), None);
    assert_eq!(mask("API key"), "API key");
    assert_eq!(compact(1e12), "1.0T");
    assert_eq!(compact(1e9), "1.0G");
    assert!(compact(1e6).ends_with('M'));
}

#[test]
fn route_specific_pricing_context_tiers_and_configuration() {
    let mut event = Event {
        key: "test".into(),
        ts: 0.0,
        tool: Tool::Claude,
        account: "a".into(),
        model: "claude-haiku-5-5".into(),
        route: "anthropic".into(),
        project: String::new(),
        session: String::new(),
        usage: Usage {
            input: 200_000,
            cache_write: 20,
            cache_write_1h: 10,
            output: 20,
            ..Usage::default()
        },
    };
    let rates = Pricing::default();
    assert!((rates.estimate(&event).unwrap() - 0.10006625).abs() < 1e-10);
    event.route.clear();
    assert_eq!(rates.backend(&event), "anthropic-compatible");
    assert_eq!(rates.estimate(&event), None);
    for (model, label) in [
        ("local:latest", "ollama"),
        ("proxy/model", "gateway"),
        ("custom", "local"),
    ] {
        event.model = model.into();
        assert_eq!(rates.backend(&event), label);
    }
    event.tool = Tool::Opencode;
    assert_eq!(rates.backend(&event), "unknown");
    event.route = "openai".into();
    event.model = "gpt-5.3-codex-spark".into();
    assert_eq!(rates.estimate(&event), None);
    event.model = "gpt-5.4".into();
    assert!(rates.estimate(&event).unwrap() > 0.5);
    event.route = "ollama".into();
    assert_eq!(rates.estimate(&event), Some(0.0));
    let cfg: Config =
        toml::from_str("[backends]\n'gpt-*'='other'\n[prices.'gpt-*']\ninput=1\noutput=2").unwrap();
    let rates = Pricing::from_config(&cfg).unwrap();
    assert_eq!(rates.backend(&event), "other");
    assert!((rates.estimate(&event).unwrap() - 0.20006).abs() < 1e-10);
    let bad: Config = toml::from_str("[prices.test]\ninput=-1\noutput=2").unwrap();
    assert!(Pricing::from_config(&bad).is_err());
}
