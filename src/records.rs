// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use chrono::{DateTime, Datelike, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub reasoning: u64,
    pub unsplit: u64,
    pub cache_write_1h: u64,
}

impl Usage {
    pub fn total(self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
            .saturating_add(self.unsplit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Codex,
    Opencode,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub key: String,
    pub ts: f64,
    pub tool: Tool,
    pub account: String,
    pub model: String,
    pub route: String,
    pub project: String,
    pub session: String,
    pub usage: Usage,
}

#[derive(Clone, Debug)]
pub struct Quota {
    pub account: String,
    pub window: String,
    pub used_percent: f64,
    pub resets_at: Option<f64>,
    pub observed_at: f64,
    pub source: String,
    pub plan: Option<String>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Context {
    pub thread: String,
    pub meta: bool,
    pub model: String,
    pub cwd: String,
    pub provider: String,
    pub cumulative: u64,
    pub resets: u64,
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(data, needle).is_some()
}

pub fn text<'a>(value: &'a Value, fallback: &'a str) -> &'a str {
    value.as_str().filter(|s| !s.is_empty()).unwrap_or(fallback)
}

pub fn count(value: &Value) -> u64 {
    const MAX: u64 = i64::MAX as u64 / 5;
    if let Some(number) = value.as_u64() {
        return if number <= MAX { number } else { 0 };
    }
    value
        .as_f64()
        .filter(|number| *number > 0.0 && *number < MAX as f64)
        .map_or(0, |number| number as u64)
}

pub fn date_time(ts: f64) -> Option<DateTime<Utc>> {
    if !(-62_104_060_800.0..253_370_764_800.0).contains(&ts) {
        return None;
    }
    let whole = ts.floor();
    DateTime::from_timestamp(whole as i64, ((ts - whole) * 1e9) as u32)
}

fn stamp(value: &Value) -> Option<f64> {
    let source = value.as_str()?;
    let parsed = DateTime::parse_from_rfc3339(source)
        .map(|time| time.to_utc())
        .ok()
        .or_else(|| {
            ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
                .iter()
                .find_map(|pattern| NaiveDateTime::parse_from_str(source, pattern).ok())
                .map(|time| time.and_utc())
        })?;
    (2..=9998)
        .contains(&parsed.year())
        .then(|| parsed.timestamp() as f64 + f64::from(parsed.timestamp_subsec_nanos()) / 1e9)
}

pub fn claude(account: &str, line: &[u8]) -> serde_json::Result<Option<Event>> {
    if !contains(line, b"\"usage\"") {
        return Ok(None);
    }
    let data: Value = serde_json::from_slice(line)?;
    let message = &data["message"];
    let model = text(&message["model"], "unknown");
    let id = text(&message["id"], text(&data["uuid"], ""));
    let Some(ts) = stamp(&data["timestamp"]) else {
        return Ok(None);
    };
    if data["type"] != "assistant" || model == "<synthetic>" || id.is_empty() {
        return Ok(None);
    }
    let raw = &message["usage"];
    let cache_write = count(&raw["cache_creation_input_tokens"]);
    let usage = Usage {
        input: count(&raw["input_tokens"]),
        cache_read: count(&raw["cache_read_input_tokens"]),
        cache_write,
        output: count(&raw["output_tokens"]),
        reasoning: count(&raw["output_tokens_details"]["thinking_tokens"]),
        cache_write_1h: count(&raw["cache_creation"]["ephemeral_1h_input_tokens"]).min(cache_write),
        ..Usage::default()
    };
    let request = text(&data["requestId"], "");
    Ok((usage.total() > 0).then(|| Event {
        key: format!("claude:{id}:{request}"),
        ts,
        tool: Tool::Claude,
        account: account.into(),
        model: model.into(),
        route: if request.starts_with("req_") {
            "anthropic"
        } else {
            ""
        }
        .into(),
        project: text(&data["cwd"], "").into(),
        session: text(&data["sessionId"], "").into(),
        usage,
    }))
}

pub fn codex(
    account: &str,
    ctx: &mut Context,
    line: &[u8],
    quotas: &mut Vec<Quota>,
) -> serde_json::Result<Option<Event>> {
    if ![
        b"\"session_meta\"".as_slice(),
        b"\"turn_context\"",
        b"\"token_count\"",
    ]
    .iter()
    .any(|needle| contains(line, needle))
    {
        return Ok(None);
    }
    let data: Value = serde_json::from_slice(line)?;
    let payload = &data["payload"];
    if !payload.is_object() {
        return Ok(None);
    }
    match data["type"].as_str() {
        Some("session_meta") if !ctx.meta => {
            ctx.meta = true;
            ctx.thread = text(&payload["id"], &ctx.thread).into();
            ctx.cwd = text(&payload["cwd"], "").into();
            ctx.provider = text(&payload["model_provider"], "openai").into();
        }
        Some("turn_context") => {
            ctx.model = text(&payload["model"], &ctx.model).into();
            ctx.cwd = text(&payload["cwd"], &ctx.cwd).into();
        }
        Some("event_msg") if payload["type"] == "token_count" => {
            if let Some(ts) = stamp(&data["timestamp"]) {
                quotas.extend(codex_quotas(account, &payload["rate_limits"], ts));
                return Ok(codex_increment(account, ctx, &payload["info"], ts));
            }
        }
        _ => {}
    }
    Ok(None)
}

fn codex_increment(account: &str, ctx: &mut Context, info: &Value, ts: f64) -> Option<Event> {
    let cumulative = count(&info["total_token_usage"]["total_tokens"]);
    let last = &info["last_token_usage"];
    let input = count(&last["input_tokens"]);
    let cached = count(&last["cached_input_tokens"]).min(input);
    let written = count(&last["cache_write_input_tokens"]).min(input - cached);
    let usage = Usage {
        input: input - cached - written,
        cache_read: cached,
        cache_write: written,
        output: count(&last["output_tokens"]),
        reasoning: count(&last["reasoning_output_tokens"]),
        ..Usage::default()
    };
    if cumulative == 0 || usage.total() == 0 {
        return None;
    }
    if cumulative < ctx.cumulative {
        ctx.resets += 1;
    }
    ctx.cumulative = cumulative;
    let mut key = format!("codex:{}:{cumulative}", ctx.thread);
    if ctx.resets > 0 {
        use std::fmt::Write;
        let _ = write!(key, ":r{}", ctx.resets);
    }
    Some(Event {
        key,
        ts,
        tool: Tool::Codex,
        account: account.into(),
        model: if ctx.model.is_empty() {
            "unknown".into()
        } else {
            ctx.model.clone()
        },
        route: if ctx.provider.is_empty() {
            "openai".into()
        } else {
            ctx.provider.clone()
        },
        project: ctx.cwd.clone(),
        session: ctx.thread.clone(),
        usage,
    })
}

fn codex_quotas(account: &str, limits: &Value, ts: f64) -> Vec<Quota> {
    if !limits.is_object() || (!limits["limit_id"].is_null() && limits["limit_id"] != "codex") {
        return Vec::new();
    }
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|slot| {
            let data = &limits[slot];
            let window = match count(&data["window_minutes"]) {
                300 => "5h".into(),
                10080 => "week".into(),
                other => format!("{other}m"),
            };
            Some(Quota {
                account: account.into(),
                window,
                used_percent: data["used_percent"].as_f64()?,
                resets_at: data["resets_at"].as_f64(),
                observed_at: ts,
                source: "codex rollout".into(),
                plan: limits["plan_type"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

pub fn claude_quotas(account: &str, data: &Value, ts: f64, source: &str) -> Vec<Quota> {
    [("five_hour", "5h"), ("seven_day", "week")]
        .into_iter()
        .filter_map(|(key, name)| {
            let item = &data[key];
            let used = item.get("used_percentage").unwrap_or(&item["used_percent"]);
            Some(Quota {
                account: account.into(),
                window: name.into(),
                used_percent: used.as_f64()?,
                resets_at: item["resets_at"].as_f64().filter(|value| *value != 0.0),
                observed_at: data["updated_at"].as_f64().unwrap_or(ts),
                source: source.into(),
                plan: None,
            })
        })
        .collect()
}

pub fn opencode(account: &str, id: &str, line: &[u8]) -> serde_json::Result<Option<Event>> {
    let data: Value = serde_json::from_slice(line)?;
    let Some(ts) = data["time"]["created"].as_f64().map(|ms| ms / 1_000.0) else {
        return Ok(None);
    };
    if data["role"] != "assistant" || date_time(ts).is_none() {
        return Ok(None);
    }
    let tokens = &data["tokens"];
    let mut usage = Usage {
        input: count(&tokens["input"]),
        cache_read: count(&tokens["cache"]["read"]),
        cache_write: count(&tokens["cache"]["write"]),
        output: count(&tokens["output"]),
        reasoning: count(&tokens["reasoning"]),
        ..Usage::default()
    };
    if tokens["total"].as_f64() != Some(usage.total() as f64) {
        usage.output += usage.reasoning;
    }
    Ok((usage.total() > 0).then(|| Event {
        key: format!("opencode:{account}:{id}"),
        ts,
        tool: Tool::Opencode,
        account: account.into(),
        model: text(&data["modelID"], "unknown").into(),
        route: text(&data["providerID"], "unknown").into(),
        project: text(&data["path"]["cwd"], "").into(),
        session: text(&data["sessionID"], "").into(),
        usage,
    }))
}
