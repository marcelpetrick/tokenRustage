// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use jiff::tz::TimeZone;
use tokenrustage::demo;
use tokenrustage::discovery::{Alerts, Config};
use tokenrustage::pricing::Pricing;
use tokenrustage::provider::{Health, Status};
use tokenrustage::records::{Event, Tool, Usage};
use tokenrustage::render::{Display, render};
use tokenrustage::snapshot::{Dataset, Group, Metric, Theme, View};
use tokenrustage::terminal::width_for_buckets;
use unicode_width::UnicodeWidthStr;

fn demo_display(width: u16, height: u16) -> Display<'static> {
    Display {
        width,
        height,
        mode: "DEMO",
        status: "",
        overlay: None,
        providers: &[],
    }
}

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
        let output = render(&snapshot, &view, demo_display(width, 46));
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
        render(&snapshot, &view, demo_display(160, 46))
    };
    let total = frame(Metric::Total);
    assert!(total.contains("▒▒▒"));
    assert!(total.contains("▒ retained daily total (split unknown)"));
    let cost = frame(Metric::Cost);
    assert!(cost.contains("░ unpriced usage"));
    assert!(cost.contains("░ retained daily total (total view only)"));
    assert!(!cost.contains("▒▒▒"));
}

#[test]
fn cost_timeline_marks_unpriced_requests_and_totals_with_partial_prices() {
    let now = 1_774_785_600.0;
    let mut data = demo::dataset(now);
    data.quotas.clear();
    let fixture = data.events.remove(0);
    let unpriced = Event {
        ts: now - 86_400.0,
        model: "unrecognized-test-model".into(),
        usage: Usage {
            input: 1_000,
            ..Usage::default()
        },
        ..fixture
    };
    let view = View {
        metric: Metric::Cost,
        theme: Theme::Plain,
        ..View::default()
    };
    let config: Config = toml::from_str("[prices.metered]\ninput=1\noutput=0").unwrap();
    let pricing = Pricing::from_config(&config).unwrap();
    let frame = |data: &Dataset| {
        let snapshot = data.snapshot(
            &view,
            now,
            &TimeZone::UTC,
            Some(width_for_buckets(160)),
            &pricing,
            &Alerts::default(),
        );
        render(&snapshot, &view, demo_display(160, 46))
    };
    data.events = vec![unpriced.clone()];
    let unknown_only = frame(&data);
    let timeline = unknown_only
        .lines()
        .skip_while(|line| !line.contains("Timeline ·"))
        .take_while(|line| !line.starts_with('╰'));
    assert!(
        timeline
            .into_iter()
            .any(|line| line.contains('░') && !line.contains("unpriced usage"))
    );
    assert!(unknown_only.contains("no usage in this bucket"));

    data.events.push(Event {
        ts: now,
        ..unpriced.clone()
    });
    data.events.push(Event {
        ts: now,
        model: "metered".into(),
        usage: Usage {
            input: 1_000_000,
            ..Usage::default()
        },
        ..unpriced
    });
    let mixed = frame(&data);
    assert!(mixed.lines().next().unwrap().contains("Today ≥$1.00"));
    assert!(mixed.contains("░ unpriced usage"));
}

#[test]
fn heatmap_compacts_hour_labels_and_short_terminals_show_resize_prompt() {
    let now = 1_774_785_600.0;
    let view = View {
        heatmap: true,
        theme: Theme::Plain,
        ..View::default()
    };
    let snapshot = demo::dataset(now).snapshot(
        &view,
        now,
        &TimeZone::UTC,
        Some(width_for_buckets(120)),
        &Pricing::default(),
        &Alerts::default(),
    );
    let compact = render(&snapshot, &view, demo_display(120, 46));
    assert!(compact.contains("Heatmap · last 4 weeks"));
    assert!(compact.contains("00    06    12    18"));
    assert!(compact.lines().any(|line| line.contains("Mon")));

    let short = render(&snapshot, &view, demo_display(120, 11));
    assert!(short.starts_with("tokenUsage2 · enlarge the terminal"));
    assert!(!short.contains("Accounts"));
    assert_eq!(short.lines().count(), 11);
}

#[test]
fn short_dashboard_reserves_room_for_hidden_accounts_and_the_timeline() {
    let now = 1_774_785_600.0;
    let data = demo::dataset(now);
    let view = View {
        metric: Metric::Output,
        theme: Theme::Plain,
        ..View::default()
    };
    let snapshot = data.snapshot(
        &view,
        now,
        &TimeZone::UTC,
        None,
        &Pricing::default(),
        &Alerts::default(),
    );
    assert!(snapshot.buckets.len() > 78 - 11);
    let output = render(
        &snapshot,
        &view,
        Display {
            status: "live",
            ..demo_display(78, 17)
        },
    );
    assert_eq!(output.lines().count(), 17);
    assert!(output.lines().all(|line| line.width() == 78));
    assert!(output.contains("+3 more · press a to filter"));
    assert!(output.contains("Timeline · day · account · output | output tokens"));
    assert!(!output.contains("Live feed"));
    assert!(output.lines().nth(15).unwrap().contains("live"));

    let minimum = render(&snapshot, &view, demo_display(78, 12));
    assert!(minimum.contains("Accounts · 4 found"));
    assert!(!minimum.contains("Timeline"));
    assert!(minimum.lines().last().unwrap().contains("? help"));
}

#[test]
fn archived_accounts_show_quota_and_provider_severity_with_the_alert() {
    let now = 1_774_785_600.0;
    let mut data = demo::dataset(now);
    data.accounts[0].origin = "archive".into();
    data.accounts[0].running = 0;
    data.quotas[0].used_percent = 93.0;
    let view = View::default();
    let snapshot = data.snapshot(
        &view,
        now,
        &TimeZone::UTC,
        Some(14),
        &Pricing::default(),
        &Alerts {
            quota_percent: 90.0,
            ..Alerts::default()
        },
    );
    let providers =
        [("Claude", Health::Degraded), ("OpenAI", Health::Outage)].map(|(provider, health)| {
            Status {
                provider,
                health,
                detail: String::new(),
                checked_at: Some(now),
                url: "",
            }
        });
    let output = render(
        &snapshot,
        &view,
        Display {
            status: "live",
            providers: &providers,
            ..demo_display(180, 46)
        },
    );
    let header = output.lines().next().unwrap();
    assert!(header.contains("\x1b[38;5;220m● Claude"));
    assert!(header.contains("\x1b[38;5;203m● OpenAI"));
    let archived = output
        .lines()
        .find(|line| line.contains("○ claude"))
        .unwrap();
    assert!(archived.contains("\x1b[38;5;203m███████░  93%"));
    assert!(output.contains("claude 5h quota at 93% · live"));
}

#[test]
fn duplicate_labels_keep_account_colors_and_large_costs_readable() {
    let now = 1_774_785_600.0;
    let mut data = demo::dataset(now);
    data.accounts.truncate(2);
    data.accounts[0].id = "alpha".into();
    data.accounts[1].id = "beta".into();
    for account in &mut data.accounts {
        account.label = "shared".into();
    }
    let fixture = data.events.remove(0);
    data.events = [("alpha", 1_000), ("beta", 2_000)]
        .map(|(account, input)| Event {
            ts: now,
            account: account.into(),
            model: "fixture".into(),
            usage: Usage {
                input,
                ..Usage::default()
            },
            ..fixture.clone()
        })
        .into();
    let config: Config = toml::from_str("[prices.fixture]\ninput=1000000\noutput=0").unwrap();
    let pricing = Pricing::from_config(&config).unwrap();
    let view = View {
        group: Group::Account,
        detail: Group::Account,
        metric: Metric::Cost,
        ..View::default()
    };
    let snapshot = data.snapshot(
        &view,
        now,
        &TimeZone::UTC,
        None,
        &pricing,
        &Alerts::default(),
    );
    assert_eq!(
        snapshot
            .breakdown
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        ["shared [beta]", "shared [alpha]"]
    );
    let output = render(&snapshot, &view, demo_display(180, 46));
    assert!(output.contains("Today $3.0K"));
    assert!(output.contains("\x1b[38;5;45m■ shared [alpha]"));
    assert!(output.contains("\x1b[38;5;80m■ shared [beta]"));
    let beta_row = output
        .lines()
        .find(|line| line.contains("\x1b[38;5;80mshared [beta]"))
        .unwrap();
    assert!(beta_row.contains("$2.0K"));
    assert!(output.contains("Σ 2 rows"));
}

#[test]
fn dashboard_describes_empty_usage_in_the_selected_bucket() {
    let view = View {
        theme: Theme::Plain,
        ..View::default()
    };
    let data = Dataset {
        accounts: vec![],
        events: vec![],
        quotas: vec![],
    };
    let snapshot = data.snapshot(
        &view,
        1_774_785_600.0,
        &TimeZone::UTC,
        None,
        &Pricing::default(),
        &Alerts::default(),
    );
    let output = render(&snapshot, &view, demo_display(160, 30));
    assert!(output.contains("no usage in this bucket"));
    assert!(output.contains("waiting for the first request…"));
}
