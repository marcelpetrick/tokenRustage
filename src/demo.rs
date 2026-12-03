// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::discovery::Account;
use crate::records::{Event, Quota, Tool, Usage};
use crate::snapshot::Dataset;

pub fn dataset(now: f64) -> Dataset {
    let profiles = [
        (
            Tool::Claude,
            "claude",
            "~/.claude",
            "max 20x",
            "claude-opus-5",
            "anthropic",
        ),
        (
            Tool::Codex,
            "codex",
            "~/.codex",
            "plus",
            "gpt-5.6-sol",
            "openai",
        ),
        (
            Tool::Codex,
            "codex-work",
            "~/.codex-work",
            "team",
            "gpt-6-astra",
            "openai",
        ),
        (
            Tool::Opencode,
            "opencode",
            "~/.local/share/opencode/opencode.db",
            "",
            "qwen3.6:35b-a3b",
            "ollama-local",
        ),
    ];
    let mut data = Dataset {
        accounts: vec![],
        events: vec![],
        quotas: vec![],
    };
    for (index, (tool, label, home, plan, model, route)) in profiles.into_iter().enumerate() {
        let id = format!("{}:{home}", tool.name());
        data.accounts.push(Account {
            id: id.clone(),
            tool,
            home: home.into(),
            label: label.into(),
            plan: (!plan.is_empty()).then(|| plan.into()),
            identity: (index < 3).then(|| format!("{label}@example.test")),
            origin: "demo".into(),
            running: u32::from(index < 2),
        });
        for day in 0..(84 - index * 12) {
            let volume = (day * 17 + day * day * 11 + 3 + index * 5) % 70 + 12;
            for step in 0..(volume / (index + 1)) {
                let seed = (day * 37 + step * 43 + index * 47) as u64;
                let ts = now
                    - (day * 86_400
                        + (if step < 4 {
                            step * 51
                        } else {
                            step * (990 + index * 230) + (seed as usize % 3600)
                        })
                        + 10
                        + index * 20) as f64;
                let project =
                    ["tokenRustage", "workbench", "weather-panel", "dotfiles"][seed as usize % 4];
                data.events.push(Event {
                    key: format!("demo:{index}:{day}:{step}"),
                    ts,
                    tool,
                    account: id.clone(),
                    model: if index == 0 && seed.is_multiple_of(3) {
                        "claude-sonnet-5".into()
                    } else {
                        model.into()
                    },
                    route: route.into(),
                    project: project.into(),
                    session: format!("{day:04}{index:02}demo"),
                    usage: Usage {
                        input: (seed * seed % 10_000) + 145,
                        cache_read: (seed * 189 % 85_000) + 912,
                        cache_write: (seed * 13 % 3_400),
                        output: (seed * 19 % 5_000) + 78,
                        reasoning: seed % 50,
                        ..Usage::default()
                    },
                });
            }
        }
        if tool != Tool::Opencode {
            for (window, used, next) in [
                ("5h", 37.0 + index as f64 * 19.0, 5400.0),
                ("week", 18.0 + index as f64 * 24.0, 288_000.0),
            ] {
                data.quotas.push(Quota {
                    account: id.clone(),
                    window: window.into(),
                    used_percent: used,
                    resets_at: Some(now + next),
                    observed_at: now - 60.0,
                    source: "demo".into(),
                    plan: Some(plan.into()),
                });
            }
        }
    }
    data.events.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    data
}
