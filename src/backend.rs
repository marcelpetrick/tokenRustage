// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

static MODEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"--model[= ]\s*(?:"([^"]*)"|'([^']*)'|([^\s;]+))"#).unwrap());
static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:function\s+([A-Za-z_][\w.:-]*)\s*(?:\(\))?|([A-Za-z_][\w.:-]*)\s*\(\))\s*\{?",
    )
    .unwrap()
});
static ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*alias\s+([A-Za-z_][\w.:-]*)=['"](.*)['"]\s*$"#).unwrap());

#[derive(Clone, Debug)]
pub struct Hint {
    pub launcher: String,
    pub source: String,
    pub label: String,
    pub models: BTreeSet<String>,
}

pub fn endpoint_label(raw: &str) -> Option<String> {
    if raw.contains('$') {
        return None;
    }
    let raw = raw.split_once("://").map_or(raw, |(_, service)| service);
    let authority = raw.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let parsed = authority.parse::<ureq::http::uri::Authority>().ok()?;
    let host = parsed.host();
    if host.is_empty() {
        return None;
    }
    Some(match parsed.port_u16() {
        Some(11434) => format!("ollama@{host}"),
        Some(port) => format!("{host}:{port}"),
        None => host.into(),
    })
}

fn block(name: &str, lines: &[&str], source: &str) -> Option<Hint> {
    let mut variables = BTreeMap::new();
    let mut models = Vec::new();
    for line in lines {
        variables.extend(crate::discovery::assignments(line));
        models.extend(
            MODEL
                .captures_iter(line)
                .filter_map(|capture| (1..=3).find_map(|i| capture.get(i)))
                .map(|value| value.as_str()),
        );
    }
    let resolve = |value: &str| {
        crate::discovery::REFERENCE
            .replace_all(value, |cap: &regex::Captures| {
                variables
                    .get(&cap[1])
                    .copied()
                    .unwrap_or(&cap[0])
                    .to_owned()
            })
            .into_owned()
    };
    let url = resolve(variables.get("ANTHROPIC_BASE_URL")?);
    let label = endpoint_label(&url)?;
    models.extend(variables.iter().filter_map(|(key, value)| {
        (key.starts_with("ANTHROPIC_") && key.ends_with("MODEL")).then_some(*value)
    }));
    let models = models
        .into_iter()
        .map(resolve)
        .filter(|model| !model.is_empty() && !model.contains('$'))
        .collect();
    Some(Hint {
        launcher: name.into(),
        source: source.into(),
        label,
        models,
    })
}

pub fn launchers(body: &str, source: &str) -> Vec<Hint> {
    let mut result = Vec::new();
    let mut shell = Vec::new();
    let mut function = None;
    let mut lines = Vec::new();
    for line in body
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
    {
        if let Some(current) = function {
            if line.trim_start().starts_with('}') {
                result.extend(block(current, &lines, source));
                function = None;
                lines.clear();
            } else {
                lines.push(line);
            }
        } else if let Some(alias) = ALIAS.captures(line) {
            result.extend(block(
                alias.get(1).unwrap().as_str(),
                &[alias.get(2).unwrap().as_str()],
                source,
            ));
        } else if let Some(start) = FUNCTION.captures(line) {
            let name = start.get(1).or_else(|| start.get(2)).unwrap().as_str();
            let rest = &line[start.get(0).unwrap().end()..];
            if rest.trim_end().ends_with('}') {
                result.extend(block(name, &[rest], source));
            } else {
                function = Some(name);
                lines.push(rest);
            }
        } else {
            shell.push(line);
        }
    }
    result.extend(block("(shell)", &shell, source));
    result
}
