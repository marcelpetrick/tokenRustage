// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::backend::Hint;
use anyhow::{Context, Result, bail};
use glob::Pattern;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

use crate::discovery::Config;
use crate::records::{Event, Tool, Usage};

#[derive(Clone, Copy, Default)]
struct Rates {
    input: f64,
    output: f64,
    read: f64,
    write: f64,
    write_hour: f64,
    long: Option<(u64, f64, f64)>,
}

impl Rates {
    fn cost(self, usage: Usage) -> f64 {
        let prompt = usage
            .input
            .saturating_add(usage.cache_read)
            .saturating_add(usage.cache_write);
        let (input_mul, output_mul) = self
            .long
            .filter(|(limit, _, _)| prompt > *limit)
            .map_or((1.0, 1.0), |(_, input, output)| (input, output));
        let hour = usage.cache_write_1h.min(usage.cache_write);
        let input = self.input * usage.input as f64
            + self.read * usage.cache_read as f64
            + self.write * (usage.cache_write - hour) as f64
            + self.write_hour * hour as f64;
        (input * input_mul + self.output * usage.output as f64 * output_mul) / 1e6
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Custom {
    input: f64,
    output: f64,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    cache_write_1h: Option<f64>,
}

#[derive(Default)]
pub struct Pricing {
    configured: Vec<(Pattern, Rates)>,
    labels: Vec<(Pattern, String)>,
    hints: BTreeMap<String, String>,
}

impl Pricing {
    pub fn from_config(config: &Config) -> Result<Self> {
        let mut configured = Vec::new();
        for (pattern, table) in &config.prices {
            let custom: Custom = table
                .clone()
                .try_into()
                .with_context(|| format!("prices.{pattern}"))?;
            let rates = Rates {
                input: custom.input,
                output: custom.output,
                read: custom.cache_read.unwrap_or(custom.input),
                write: custom.cache_write.unwrap_or(custom.input),
                write_hour: custom
                    .cache_write_1h
                    .or(custom.cache_write)
                    .unwrap_or(custom.input),
                long: None,
            };
            if [
                rates.input,
                rates.output,
                rates.read,
                rates.write,
                rates.write_hour,
            ]
            .iter()
            .any(|n| !n.is_finite() || *n < 0.0)
            {
                bail!("prices.{pattern} must contain finite nonnegative rates");
            }
            configured.push((Pattern::new(pattern)?, rates));
        }
        let mut labels = Vec::new();
        for (pattern, label) in &config.backends {
            labels.push((Pattern::new(pattern)?, label.as_str().unwrap_or("").into()));
        }
        Ok(Self {
            configured,
            labels,
            hints: BTreeMap::new(),
        })
    }

    pub fn set_hints(&mut self, hints: &[Hint]) {
        let mut models = BTreeMap::<_, BTreeSet<_>>::new();
        for hint in hints {
            for model in &hint.models {
                models
                    .entry(model.clone())
                    .or_default()
                    .insert(hint.label.as_str());
            }
        }
        self.hints = models
            .into_iter()
            .map(|(model, labels)| {
                let labels = labels.into_iter().collect::<Vec<_>>();
                let label = if labels.len() == 1 {
                    labels[0].into()
                } else {
                    format!("multiple endpoints ({})", labels.join(" / "))
                };
                (model, label)
            })
            .collect();
    }

    pub fn backend<'a>(&'a self, event: &'a Event) -> &'a str {
        if let Some((_, label)) = self
            .labels
            .iter()
            .find(|(pattern, label)| !label.is_empty() && pattern.matches(&event.model))
        {
            return label;
        }
        if !event.route.is_empty() {
            return &event.route;
        }
        if event.tool != Tool::Claude {
            return "unknown";
        }
        if let Some(label) = self.hints.get(&event.model) {
            return label;
        }
        if event.model.starts_with("claude-") {
            "anthropic-compatible"
        } else if event.model.contains(':') {
            "ollama"
        } else if event.model.contains('/') {
            "gateway"
        } else {
            "local"
        }
    }

    pub fn estimate(&self, event: &Event) -> Option<f64> {
        self.configured
            .iter()
            .find(|(pattern, _)| pattern.matches(&event.model))
            .map(|(_, rate)| *rate)
            .or_else(|| listed(&event.model, &event.route))
            .map(|rate| rate.cost(event.usage))
    }
}

fn listed(model: &str, route: &str) -> Option<Rates> {
    match route.to_ascii_lowercase().as_str() {
        "local" | "ollama" | "ollama-local" | "lmstudio" | "lm-studio" => Some(Rates::default()),
        "anthropic" => ANTHROPIC
            .iter()
            .find(|(prefix, ..)| model.starts_with(prefix))
            .map(|(_, input, output, cached, long)| Rates {
                input: *input,
                output: *output,
                read: cached.unwrap_or(input * 0.1),
                write: input * 1.25,
                write_hour: input * 2.0,
                long: long.then_some((100_000, 5.0, 5.0)),
            }),
        "openai"
            if !["gpt-5.5-pro", "gpt-5.3-codex-spark"]
                .iter()
                .any(|name| model.starts_with(name)) =>
        {
            OPENAI
                .iter()
                .find(|(prefix, ..)| model.starts_with(prefix))
                .map(|(_, input, read, output, write, long)| Rates {
                    input: *input,
                    output: *output,
                    read: *read,
                    write: *write,
                    write_hour: *write,
                    long: long.then_some((272_000, 2.0, 1.5)),
                })
        }
        _ => None,
    }
}

// USD per million tokens from the pinned upstream pricing table.
const ANTHROPIC: &[(&str, f64, f64, Option<f64>, bool)] = &[
    ("claude-fable-5-1", 10.0, 50.0, Some(0.25), false),
    ("claude-fable-5", 10.0, 50.0, None, false),
    ("claude-mythos-5-1", 10.0, 50.0, Some(0.25), false),
    ("claude-mythos-5", 10.0, 50.0, None, false),
    ("claude-opus-5-5", 4.0, 20.0, Some(0.2), false),
    ("claude-opus-5", 5.0, 25.0, None, false),
    ("claude-opus-4-8", 5.0, 25.0, None, false),
    ("claude-opus-4-7", 5.0, 25.0, None, false),
    ("claude-opus-4-6", 5.0, 25.0, None, false),
    ("claude-sonnet-5-5", 2.0, 10.0, Some(0.1), false),
    ("claude-sonnet-5", 2.0, 10.0, None, false),
    ("claude-sonnet-4-6", 3.0, 15.0, None, false),
    ("claude-haiku-5-5", 0.1, 0.5, None, true),
    ("claude-haiku-4-5", 1.0, 5.0, None, false),
];
const OPENAI: &[(&str, f64, f64, f64, f64, bool)] = &[
    ("gpt-6-astra", 10.0, 1.0, 50.0, 12.5, true),
    ("gpt-6.1-sol", 2.0, 0.1, 10.0, 2.5, true),
    ("gpt-6.1-terra", 1.0, 0.05, 5.0, 1.25, true),
    ("gpt-6-sol", 2.0, 0.2, 10.0, 2.5, true),
    ("gpt-6-luna", 0.1, 0.01, 0.5, 0.125, true),
    ("gpt-5.6-sol", 4.0, 0.4, 20.0, 5.0, true),
    ("gpt-5.6-cyber", 12.5, 1.25, 75.0, 15.625, false),
    ("gpt-5.6-terra", 2.0, 0.2, 12.0, 2.5, true),
    ("gpt-5.6-luna", 0.2, 0.02, 1.2, 0.25, true),
    ("gpt-rosalind-research", 5.0, 0.5, 25.0, 0.0, false),
    ("gpt-5.5", 5.0, 0.5, 30.0, 0.0, true),
    ("daybreak-blue", 4.0, 0.4, 20.0, 0.0, false),
    ("daybreak-red", 12.5, 1.25, 75.0, 0.0, false),
    ("gpt-5.4-mini", 0.75, 0.075, 4.5, 0.0, false),
    ("gpt-5.4", 2.5, 0.25, 15.0, 0.0, true),
    ("gpt-5.3-codex", 1.75, 0.175, 14.0, 0.0, false),
    ("gpt-5.3", 1.75, 0.175, 14.0, 0.0, false),
    ("gpt-5.2", 1.75, 0.175, 14.0, 0.0, false),
];
