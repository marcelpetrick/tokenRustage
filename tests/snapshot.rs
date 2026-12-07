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
        &jiff::tz::TimeZone::get("Europe/Berlin").unwrap(),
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
    assert_eq!(encoded["accounts"][3]["identity"], "");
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
        &jiff::tz::TimeZone::UTC,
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
    assert_eq!(iso(None, &jiff::tz::TimeZone::UTC), None);
    assert_eq!(mask("API key"), "API key");
    assert_eq!(mask("Véronique@localhost"), "V…@localhost");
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

#[test]
fn buckets_and_heatmaps_follow_local_days_across_dst_transitions() {
    use jiff::{Timestamp, tz::TimeZone};
    use tokenrustage::records::unix_seconds;
    use tokenrustage::snapshot::Dataset;

    let zone = TimeZone::get("Europe/Berlin").unwrap();
    let fixture = demo::dataset(1_798_900_000.0).events.remove(0);
    let at = |s: &str| unix_seconds(s.parse::<Timestamp>().unwrap());
    for (first, second, now, hours) in [
        (
            "2026-03-29T00:30:00Z",
            "2026-03-29T01:30:00Z",
            "2026-03-29T22:30:00Z",
            [1, 3],
        ),
        (
            "2026-10-25T00:15:00Z",
            "2026-10-25T01:15:00Z",
            "2026-10-25T21:00:00Z",
            [2, 2],
        ),
    ] {
        let events = [first, second]
            .into_iter()
            .map(|ts| Event {
                ts: at(ts),
                usage: Usage {
                    input: 1,
                    ..Usage::default()
                },
                ..fixture.clone()
            })
            .collect();
        let data = Dataset {
            accounts: vec![],
            events,
            quotas: vec![],
        };
        let report = data.snapshot(
            &View::default(),
            at(now),
            &zone,
            None,
            &Pricing::default(),
            &Alerts::default(),
        );
        assert_eq!(report.buckets[0].total.total, 2);
        for hour in hours {
            assert_eq!(
                report.heatmap[6][hour],
                if hours[0] == hours[1] { 2 } else { 1 }
            );
        }
        assert_eq!(report.heatmap[6].into_iter().sum::<u64>(), 2);
    }
}

#[test]
fn shared_session_prefixes_never_merge_requests_from_distinct_sessions() {
    use jiff::tz::TimeZone;
    use tokenrustage::snapshot::Dataset;
    let now = 1_798_900_000.0;
    let fixture = demo::dataset(now).events.remove(0);
    let mut events = vec![
        Event {
            ts: f64::NEG_INFINITY,
            ..fixture.clone()
        },
        Event {
            ts: now - 7.0 * 86_400.0,
            ..fixture.clone()
        },
    ];
    events.extend(
        [
            "12345678-first",
            "12345678-second",
            "unshared-session",
            "",
            "-",
        ]
        .into_iter()
        .map(|id| Event {
            ts: now,
            session: id.into(),
            project: "fixture".into(),
            ..fixture.clone()
        }),
    );
    let data = Dataset {
        accounts: vec![],
        events,
        quotas: vec![],
    };
    let view = View {
        group: Group::Session,
        detail: Group::Session,
        ..View::default()
    };
    let rpt = data.snapshot(
        &view,
        now,
        &TimeZone::UTC,
        Some(4),
        &Pricing::default(),
        &Alerts::default(),
    );
    let keys = &rpt.buckets[rpt.selected].groups;
    for name in [
        "fixture · 12345678-first",
        "fixture · 12345678-second",
        "fixture · unshared",
        "fixture · (no session)",
        "fixture · -",
    ] {
        assert!(keys.contains_key(name), "{name}");
    }
    assert!(rpt.breakdown.iter().all(|row| row.extra.contains('→')));
    assert_eq!(rpt.breakdown.len(), 5);
    assert_eq!(rpt.totals.all.calls, 6);
    assert_eq!(rpt.buckets[rpt.selected].total.calls, 5);
    let mut csv = Vec::new();
    rpt.write_csv(&view, &mut csv, true).unwrap();
    assert!(
        String::from_utf8(csv)
            .unwrap()
            .contains(",session,fixture · 12345678-first,")
    );
}

#[test]
fn burn_alert_reports_historical_comparison_only_when_available() {
    use jiff::tz::TimeZone;
    use tokenrustage::snapshot::Dataset;

    let now = 1_798_900_000.0;
    let fixture = demo::dataset(now).events.remove(0);
    let recent = Event {
        ts: now - 30.0,
        usage: Usage {
            input: 1_000,
            ..Usage::default()
        },
        ..fixture.clone()
    };
    let prior = Event {
        ts: now - 600.0,
        usage: Usage {
            input: 20,
            ..Usage::default()
        },
        ..fixture
    };
    let mut data = Dataset {
        accounts: vec![],
        events: vec![recent],
        quotas: vec![],
    };
    let report = |data: &Dataset| {
        data.snapshot(
            &View::default(),
            now,
            &TimeZone::UTC,
            None,
            &Pricing::default(),
            &Alerts {
                burn_floor: 100.0,
                burn_factor: 5.0,
                ..Alerts::default()
            },
        )
    };
    let first = report(&data);
    assert_eq!(first.alerts.len(), 1);
    let (key, message) = &first.alerts[0];
    assert!(key.starts_with("burn:"));
    assert_eq!(message, "total-token burn 200 tok/min (5m avg, incl cache)");

    data.events.insert(0, prior);
    let later = report(&data);
    assert_eq!(
        later.alerts,
        [(key.clone(), format!("{message}, 10x the typical 20"))]
    );
}
