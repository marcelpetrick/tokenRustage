// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use jiff::tz::TimeZone;
use tokenrustage::demo;
use tokenrustage::discovery::{Alerts, Config};
use tokenrustage::pricing::Pricing;
use tokenrustage::records::{Tool, Usage};
use tokenrustage::render::{Display, render};
use tokenrustage::snapshot::{Metric, Theme, View};
use tokenrustage::terminal::width_for_buckets;

#[test]
fn dashboard_keeps_quota_columns_aligned_and_shows_historical_feed() {
    // 2026-03-29 12:00 UTC
    let now = 1_774_785_600.0;
    let mut data = demo::dataset(now);
    let mut request = data
        .events
        .iter()
        .find(|event| event.tool == Tool::Claude)
        .unwrap()
        .clone();
    request.ts = now - 60.0;
    request.model = "claude-sonnet-4-6".into();
    request.usage = Usage {
        input: 20,
        output: 5,
        ..Usage::default()
    };
    let mut previous = request.clone();
    previous.ts -= 86_400.0;
    data.events = vec![previous, request];

    let pricing = Pricing::from_config(&Config::default()).unwrap();
    let frame = |width, metric| {
        let view = View {
            theme: Theme::Plain,
            metric,
            ..View::default()
        };
        let snapshot = data.snapshot(
            &view,
            now,
            &TimeZone::UTC,
            Some(width_for_buckets(width)),
            &pricing,
            &Alerts::default(),
        );
        let output = render(
            &snapshot,
            &view,
            Display {
                width,
                height: 46,
                mode: "DEMO",
                status: "",
                overlay: None,
                providers: &[],
            },
        );
        (snapshot.buckets.len(), output)
    };

    let (buckets, compact) = frame(80, Metric::Total);
    assert_eq!(buckets, 14);
    let headings = compact
        .lines()
        .find(|line| line.contains("5h quota"))
        .unwrap();
    let five_hour = headings.find("5h quota").unwrap();
    let weekly = headings.find("Weekly quota").unwrap();
    let claude = compact
        .lines()
        .find(|line| line.contains("· claude") || line.contains("● claude"))
        .unwrap();
    assert!(
        claude
            .chars()
            .skip(five_hour)
            .take(18)
            .collect::<String>()
            .contains("37%")
    );
    assert!(
        claude
            .chars()
            .skip(weekly)
            .take(19)
            .collect::<String>()
            .contains("18%")
    );
    assert!(compact.contains("Σ 1 rows"));
    assert!(compact.lines().next().unwrap().contains("All 50"));
    assert!(compact.lines().last().unwrap().contains("? help"));

    let (_, wide) = frame(160, Metric::Cost);
    assert!(
        wide.lines().any(|line| line.contains("Time")
            && line.contains("Account")
            && line.contains("Total"))
    );
    assert!(
        wide.lines()
            .any(|line| line.contains("28 Mar") && line.contains("claude"))
    );
    assert!(
        wide.lines()
            .any(|line| line.contains("┤") && line.contains("<$0.01"))
    );
    assert!(wide.contains("Σ 1 rows"));
    assert!(!wide.contains("$0.00"));
}

#[test]
fn timeline_distinguishes_retained_and_unpriced_usage() {
    let now = 1_774_785_600.0;
    let mut data = demo::dataset(now);
    let mut retained = data
        .events
        .iter()
        .find(|event| event.tool == Tool::Claude)
        .unwrap()
        .clone();
    retained.ts = now - 60.0;
    retained.model = "unknown-test-model".into();
    retained.usage = Usage {
        unsplit: 1_000,
        ..Usage::default()
    };
    data.events = vec![retained];

    let pricing = Pricing::from_config(&Config::default()).unwrap();
    let frame = |metric| {
        let view = View {
            metric,
            theme: Theme::Plain,
            ..View::default()
        };
        let snapshot = data.snapshot(
            &view,
            now,
            &TimeZone::UTC,
            Some(width_for_buckets(160)),
            &pricing,
            &Alerts::default(),
        );
        render(
            &snapshot,
            &view,
            Display {
                width: 160,
                height: 46,
                mode: "DEMO",
                status: "",
                overlay: None,
                providers: &[],
            },
        )
    };
    let total = frame(Metric::Total);
    assert!(total.contains("▒▒▒"));
    assert!(total.contains("▒ retained daily total (split unknown)"));
    let cost = frame(Metric::Cost);
    assert!(cost.contains("░ unpriced usage"));
    assert!(cost.contains("░ retained daily total (total view only)"));
    assert!(!cost.contains("▒▒▒"));
}
