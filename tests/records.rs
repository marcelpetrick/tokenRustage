// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use serde_json::{Value, json};
use tokenrustage::records::{self, Context, Tool};

#[test]
fn claude_normalization_and_malformed_lines() {
    let source = br#"{"type":"assistant","timestamp":"2026-11-24T11:00:00Z","requestId":"req_fictional","uuid":"fallback","cwd":"/sample","sessionId":"session","message":{"id":"m","model":"claude-sonnet-4-6","usage":{"input_tokens":10,"cache_read_input_tokens":20,"cache_creation_input_tokens":30,"cache_creation":{"ephemeral_1h_input_tokens":42},"output_tokens":5,"output_tokens_details":{"thinking_tokens":2}}}}"#;
    let item = records::claude("source", source).unwrap().unwrap();
    assert_eq!(item.key, "claude:m:req_fictional");
    assert_eq!(item.route, "anthropic");
    assert_eq!(item.tool.name(), "claude");
    assert_eq!(item.usage.total(), 65);
    assert_eq!(item.usage.reasoning, 2);
    assert_eq!(item.usage.cache_write_1h, 30);
    assert!(records::claude("source", b"unrelated").unwrap().is_none());
    assert!(records::claude("source", br#"{"usage":"#).is_err());
    let mut value: Value = serde_json::from_slice(source).unwrap();
    value["requestId"] = json!("local");
    value["timestamp"] = json!("2026-11-24 11:00:00.12");
    value["message"]["id"] = Value::Null;
    let item = records::claude("source", &value_to_bytes(&value))
        .unwrap()
        .unwrap();
    assert_eq!(item.key, "claude:fallback:local");
    assert!(item.route.is_empty());
    assert!(records::date_time(item.ts).is_some());
    for (field, invalid) in [("timestamp", "nope"), ("type", "user"), ("uuid", "")] {
        let mut bad = value.clone();
        bad[field] = json!(invalid);
        assert!(
            records::claude("source", &value_to_bytes(&bad))
                .unwrap()
                .is_none()
        );
    }
    value["message"]["model"] = json!("<synthetic>");
    assert!(
        records::claude("source", &value_to_bytes(&value))
            .unwrap()
            .is_none()
    );
}

fn value_to_bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

#[test]
fn codex_context_quota_updates_and_compaction() {
    let mut ctx = Context::default();
    let mut quotas = Vec::new();
    for line in [
        br#"{"type":"session_meta","payload":{"id":"fake","cwd":"/old"}}"#.as_slice(),
        br#"{"type":"session_meta","payload":{"id":"ignored"}}"#,
        br#"{"type":"turn_context","payload":{"model":"gpt-5.4","cwd":"/new"}}"#,
        br#"{"type":"turn_context","payload":false}"#,
        br#"{"type":"unrelated"}"#,
        br#"{"type":"event_msg","payload":{"type":"other","tag":"token_count"}}"#,
        br#"{"type":"event_msg","payload":{"type":"token_count"}}"#,
    ] {
        assert!(
            records::codex("c", &mut ctx, line, &mut quotas)
                .unwrap()
                .is_none()
        );
    }
    assert!(records::codex("c", &mut ctx, br#"{"token_count":"#, &mut quotas).is_err());
    for (cumulative, suffix) in [
        (0, None),
        (120, Some("120")),
        (120, Some("120")),
        (50, Some("50:r1")),
    ] {
        let line = json!({"type":"event_msg","timestamp":"2026-11-24T11:00:00Z","payload":{
            "type":"token_count", "rate_limits":{"limit_id":"codex","plan_type":"plus",
                "primary":{"used_percent":80,"resets_at":1795520000,"window_minutes":300},
                "secondary":{"used_percent":20,"window_minutes":10080}},
            "info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":80,"cache_write_input_tokens":10,"output_tokens":20,"reasoning_output_tokens":4},
            "total_token_usage":{"total_tokens":cumulative}}
        }});
        let item = records::codex("c", &mut ctx, &value_to_bytes(&line), &mut quotas).unwrap();
        if let Some(suffix) = suffix {
            let item = item.unwrap();
            assert_eq!(item.key, format!("codex:fake:{suffix}"));
            assert_eq!(item.project, "/new");
            assert_eq!(item.route, "openai");
            assert_eq!(item.usage.input, 10);
            assert_eq!(item.usage.total(), 120);
            assert_eq!(item.tool.name(), "codex");
        } else {
            assert!(item.is_none());
        }
    }
    let empty = json!({"type":"event_msg","timestamp":"2026-11-24T11:00:00Z","payload":{
        "type":"token_count","info":{"total_token_usage":{"total_tokens":120}}
    }});
    assert!(
        records::codex("c", &mut ctx, &value_to_bytes(&empty), &mut quotas)
            .unwrap()
            .is_none()
    );
    assert_eq!(quotas[0].window, "5h");
    assert_eq!(quotas[0].used_percent, 80.0);
    assert_eq!(quotas[1].window, "week");
    for rate in [
        Value::Null,
        json!({"limit_id":"other"}),
        json!({"primary":{"used_percent":true}}),
        json!({"primary":{"used_percent":5,"window_minutes":20}}),
    ] {
        let line = json!({"timestamp":"2026-11-24T11:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":rate}});
        assert!(
            records::codex("c", &mut ctx, &value_to_bytes(&line), &mut quotas)
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(quotas.last().unwrap().window, "20m");
    let line = br#"{"timestamp":"2026-11-24T11:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":1},"total_token_usage":{"total_tokens":1}}}}"#;
    let fallback = records::codex("c", &mut Context::default(), line, &mut Vec::new())
        .unwrap()
        .unwrap();
    assert_eq!(
        (fallback.model.as_str(), fallback.route.as_str()),
        ("unknown", "openai")
    );
}

#[test]
fn opencode_reasoning_quota_and_numeric_bounds() {
    let mut data = json!({"role":"assistant","time":{"created":1795520000000_i64},"modelID":"model","providerID":"provider","path":{"cwd":"/sample"},"sessionID":"s",
        "tokens":{"input":10,"output":6,"reasoning":3,"cache":{"read":100,"write":2}}});
    let parse = |value: &Value| records::opencode("a", "m", &value_to_bytes(value)).unwrap();
    let item = parse(&data).unwrap();
    assert_eq!(item.tool, Tool::Opencode);
    assert_eq!(item.tool.name(), "opencode");
    assert_eq!(item.usage.output, 9);
    assert_eq!(item.key, "opencode:a:m");
    data["tokens"]["total"] = json!(118);
    assert_eq!(parse(&data).unwrap().usage.output, 6);
    data["tokens"] = json!({});
    assert!(parse(&data).is_none());
    data["role"] = json!("user");
    assert!(parse(&data).is_none());
    data["role"] = json!("assistant");
    data["time"]["created"] = json!(1e30);
    assert!(parse(&data).is_none());
    data["time"]["created"] = Value::Null;
    assert!(parse(&data).is_none());
    assert!(records::opencode("a", "m", b"{").is_err());
    assert_eq!(records::count(&json!(1.99)), 1);
    for value in [json!(-1), json!(u64::MAX), json!(true), json!("8")] {
        assert_eq!(records::count(&value), 0);
    }
    assert!(records::date_time(f64::NAN).is_none());
    let quotas = records::claude_quotas(
        "a",
        &json!({
            "updated_at":42, "five_hour":{"used_percentage":93.5,"resets_at":0},
            "seven_day":{"used_percent":90,"resets_at":50}
        }),
        10.0,
        "test",
    );
    assert_eq!(quotas[0].observed_at, 42.0);
    assert_eq!(quotas[0].resets_at, None);
    assert_eq!(quotas[1].resets_at, Some(50.0));
    assert!(records::claude_quotas("a", &json!({}), 10.0, "test").is_empty());
}
