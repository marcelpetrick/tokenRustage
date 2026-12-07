// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tokenrustage::demo;
use tokenrustage::discovery::Alerts;
use tokenrustage::pricing::Pricing;
use tokenrustage::provider::{ENDPOINTS, Endpoint, Health, Monitor, fetch, parse};
use tokenrustage::render::{Display, render};
use tokenrustage::snapshot::{Metric, Theme, View};

fn body(state: &str, second: Option<&str>) -> Value {
    let mut components = vec![
        json!({"name":"claude code","status":state}),
        json!({"status":"major_outage"}),
        json!({"name":"irrelevant","status":"major_outage"}),
    ];
    if let Some(other) = second {
        components.push(json!({"name":"Claude API (api.anthropic.com)","status":other}));
    }
    json!({ "components": components })
}

#[test]
fn status_only_uses_tracked_components() {
    let endpoint = ENDPOINTS[0];
    assert_eq!(
        parse(endpoint, &json!(null), 42.0).detail,
        "invalid response"
    );
    assert_eq!(
        parse(endpoint, &json!({"components":[]}), 42.0).detail,
        "required components not listed"
    );
    let mut statuses = Vec::new();
    for (a, b, health) in [
        ("operational", Some("operational"), Health::Operational),
        ("operational", None, Health::Unknown),
        (
            "operational",
            Some("under_maintenance"),
            Health::Maintenance,
        ),
        ("major_outage", None, Health::Degraded),
        ("major_outage", Some("major_outage"), Health::Outage),
        ("degraded_performance", Some("unknown"), Health::Degraded),
    ] {
        let status = parse(endpoint, &body(a, b), 1_798_900_000.0);
        assert_eq!(status.health, health);
        assert_eq!(
            status.json(&jiff::tz::TimeZone::UTC)["health"],
            health.name()
        );
        statuses.push(status);
    }
    let time = 1_798_900_000.0;
    let dataset = demo::dataset(time);
    let view = View {
        theme: Theme::Amber,
        metric: Metric::Cost,
        heatmap: true,
        ..View::default()
    };
    let snapshot = dataset.snapshot(
        &view,
        time + 6000.0,
        &jiff::tz::TimeZone::UTC,
        Some(12),
        &Pricing::default(),
        &Alerts::default(),
    );
    let frame = render(
        &snapshot,
        &view,
        Display {
            width: 160,
            height: 44,
            mode: "DEMO",
            status: "test",
            overlay: None,
            providers: &statuses[..2],
        },
    );
    assert!(frame.contains("Claude"));
    assert!(frame.contains("Heatmap"));
    assert!(frame.contains("?% reset"));
}

fn fixture(endpoint: Endpoint, _: Duration) -> tokenrustage::provider::Status {
    parse(
        endpoint,
        &json!({"components":endpoint.components.map(|name| json!({"name":name,"status":"operational"}))}),
        42.0,
    )
}

#[test]
fn monitor_is_opt_in_and_caches_fresh_results() {
    let mut disabled = Monitor::new(
        false,
        Duration::from_secs(30),
        Duration::from_secs(1),
        fixture,
    );
    disabled.wait();
    assert!(disabled.statuses().is_empty());
    let mut enabled = Monitor::new(
        true,
        Duration::from_secs(30),
        Duration::from_secs(1),
        fixture,
    );
    assert_eq!(enabled.statuses()[0].health, Health::Unknown);
    enabled.wait();
    assert!(
        enabled
            .statuses()
            .iter()
            .all(|s| s.health == Health::Operational)
    );
    enabled.poll();
    assert_eq!(enabled.statuses()[0].checked_at, Some(42.0));
    let mut poll_only = Monitor::new(
        true,
        Duration::from_secs(30),
        Duration::from_secs(1),
        fixture,
    );
    poll_only.poll();
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    while poll_only.statuses()[0].health != Health::Operational {
        assert!(std::time::Instant::now() < deadline);
        poll_only.poll();
        thread::yield_now();
    }
}

fn accept_request(socket: &mut TcpStream) {
    let mut input = BufReader::new(socket);
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
    }
}

#[test]
fn fetch_enforces_the_body_limit_and_recovers_from_http_and_json_errors() {
    for (code, payload, expected) in [
        (
            "200 OK",
            body("operational", Some("operational")).to_string(),
            "all tracked components operational",
        ),
        ("200 OK", "{".into(), "invalid response"),
        ("200 OK", " ".repeat(1_000_001), "response too large"),
        (
            "503 Service Unavailable",
            "".into(),
            "status request failed",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let uri = format!("http://{}", listener.local_addr().unwrap());
        let client = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            accept_request(&mut socket);
            write!(
                socket,
                "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            )
            .unwrap();
        });
        let endpoint = Endpoint {
            url: Box::leak(uri.into_boxed_str()),
            ..ENDPOINTS[0]
        };
        let status = fetch(endpoint, Duration::from_secs(2));
        client.join().unwrap();
        assert_eq!(status.detail, expected);
    }
}

#[test]
fn fetch_reports_an_interrupted_response_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let uri = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        accept_request(&mut socket);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n{")
            .unwrap();
    });
    let endpoint = Endpoint {
        url: Box::leak(uri.into_boxed_str()),
        ..ENDPOINTS[0]
    };
    assert_eq!(
        fetch(endpoint, Duration::from_secs(2)).detail,
        "status response read failed"
    );
    server.join().unwrap();
}
