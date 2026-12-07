// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::io::Read;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::Serialize;
use serde_json::{Value, json};

use crate::app::now;
use crate::snapshot::iso;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Unknown,
    Operational,
    Maintenance,
    Degraded,
    Outage,
}

impl Health {
    pub fn name(self) -> &'static str {
        match self {
            Self::Operational => "operational",
            Self::Maintenance => "maintenance",
            Self::Degraded => "degraded",
            Self::Outage => "outage",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Endpoint {
    pub provider: &'static str,
    pub url: &'static str,
    pub components: [&'static str; 2],
}

pub const ENDPOINTS: [Endpoint; 2] = [
    Endpoint {
        provider: "Claude",
        url: "https://status.claude.com/api/v2/components.json",
        components: ["Claude API (api.anthropic.com)", "Claude Code"],
    },
    Endpoint {
        provider: "OpenAI",
        url: "https://status.openai.com/api/v2/components.json",
        components: ["Codex API", "CLI"],
    },
];

#[derive(Clone, Debug)]
pub struct Status {
    pub provider: &'static str,
    pub health: Health,
    pub detail: String,
    pub checked_at: Option<f64>,
    pub url: &'static str,
}

impl Status {
    fn new(
        endpoint: Endpoint,
        health: Health,
        detail: impl Into<String>,
        checked_at: Option<f64>,
    ) -> Self {
        Self {
            provider: endpoint.provider,
            health,
            detail: detail.into(),
            checked_at,
            url: endpoint.url,
        }
    }

    pub fn json(&self, tz: &jiff::tz::TimeZone) -> Value {
        json!({"provider":self.provider,"health":self.health,"detail":self.detail,"checked_at":iso(self.checked_at,tz),"url":self.url})
    }
}

pub fn parse(endpoint: Endpoint, body: &Value, time: f64) -> Status {
    let Some(components) = body["components"].as_array() else {
        return Status::new(endpoint, Health::Unknown, "invalid response", Some(time));
    };
    let mut found = [None; 2];
    for component in components {
        let (Some(name), Some(status)) = (component["name"].as_str(), component["status"].as_str())
        else {
            continue;
        };
        let Some(index) = endpoint
            .components
            .iter()
            .position(|label| label.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        found[index] = Some(match status {
            "operational" => Health::Operational,
            "under_maintenance" => Health::Maintenance,
            "degraded_performance" | "partial_outage" => Health::Degraded,
            "major_outage" => Health::Outage,
            _ => Health::Unknown,
        });
    }
    if found == [None, None] {
        return Status::new(
            endpoint,
            Health::Unknown,
            "required components not listed",
            Some(time),
        );
    }
    let top = found
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(Health::Unknown);
    let health = match top {
        Health::Outage if found == [Some(Health::Outage); 2] => Health::Outage,
        Health::Outage => Health::Degraded,
        Health::Operational if found != [Some(Health::Operational); 2] => Health::Unknown,
        other => other,
    };
    let affected = endpoint
        .components
        .iter()
        .zip(found)
        .filter_map(|(name, state)| match state {
            Some(Health::Operational) => None,
            Some(state) => Some(format!("{name}: {}", state.name())),
            None => Some(format!("not listed: {name}")),
        })
        .collect::<Vec<_>>();
    let detail = if affected.is_empty() {
        "all tracked components operational".into()
    } else {
        affected.join(", ")
    };
    Status::new(endpoint, health, detail, Some(time))
}

pub fn fetch(endpoint: Endpoint, timeout: Duration) -> Status {
    let time = now();
    let action = || -> Result<Value> {
        #[allow(
            deprecated,
            reason = "Preserve the ring backend and existing native build requirements"
        )]
        let crypto = rustls::crypto::ring::default_provider();
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .max_redirects(0)
            .proxy(None)
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .unversioned_rustls_crypto_provider(crypto.into())
                    .build(),
            )
            .build()
            .new_agent();
        let reply = agent
            .get(endpoint.url)
            .header("User-Agent", "tokenUsage2/provider-status")
            .call()
            .map_err(|_| anyhow::anyhow!("status request failed"))?;
        let mut bytes = Vec::new();
        reply
            .into_body()
            .into_reader()
            .take(1_000_001)
            .read_to_end(&mut bytes)
            .map_err(|_| anyhow::anyhow!("status response read failed"))?;
        if bytes.len() > 1_000_000 {
            bail!("response too large");
        }
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("invalid response"))
    };
    match action() {
        Ok(value) => parse(endpoint, &value, time),
        Err(error) => Status::new(endpoint, Health::Unknown, error.to_string(), Some(time)),
    }
}

type Fetcher = fn(Endpoint, Duration) -> Status;

#[cfg(test)]
#[path = "../tests/support/provider.rs"]
mod tests;

pub struct Monitor {
    statuses: Vec<Status>,
    pending: Option<Receiver<Vec<Status>>>,
    started: Option<Instant>,
    refresh: Duration,
    timeout: Duration,
    fetcher: Fetcher,
}

impl Monitor {
    pub fn new(enabled: bool, refresh: Duration, timeout: Duration, fetcher: Fetcher) -> Self {
        let statuses = if enabled {
            ENDPOINTS
                .iter()
                .map(|endpoint| Status::new(*endpoint, Health::Unknown, "checking…", None))
                .collect()
        } else {
            Vec::new()
        };
        Self {
            statuses,
            pending: None,
            started: None,
            refresh,
            timeout,
            fetcher,
        }
    }

    pub fn enabled(&self) -> bool {
        !self.statuses.is_empty()
    }

    pub fn poll(&mut self) {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(fresh) => {
                    self.statuses = fresh;
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => return,
            }
        }
        if !self.enabled() || self.started.is_some_and(|ts| ts.elapsed() < self.refresh) {
            return;
        }
        let (send, receive) = mpsc::channel();
        let fetcher = self.fetcher;
        let timeout = self.timeout;
        self.started = Some(Instant::now());
        self.pending = Some(receive);
        let _ = thread::Builder::new()
            .name("tokenusage2-provider-status".into())
            .spawn(move || {
                let statuses = ENDPOINTS
                    .into_iter()
                    .map(|endpoint| fetcher(endpoint, timeout))
                    .collect();
                let _ = send.send(statuses);
            });
    }

    pub fn statuses(&self) -> &[Status] {
        &self.statuses
    }

    pub fn wait(&mut self) {
        self.poll();
        if let Some(pending) = self.pending.take()
            && let Ok(fresh) = pending.recv_timeout(self.timeout * 2 + Duration::from_secs(1))
        {
            self.statuses = fresh;
        }
    }
}
