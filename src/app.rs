// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{ArgAction, Parser, ValueEnum};
use jiff::{Timestamp, tz::TimeZone};

use crate::archive::{Archive, meta};
use crate::demo;
use crate::discovery::{
    Account, Config, Discovery, Env, Paths, discover, display_path, load_config,
};
use crate::ingest::{Scan, scan};
use crate::pricing::Pricing;
use crate::provider::{Monitor, fetch};
use crate::reconcile;
use crate::snapshot::{Dataset, Group, Metric, Period, Theme, View, iso, mask};

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
enum Color {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Parser, Debug)]
#[command(
    name = "tokenusage2",
    version,
    about = "Local token usage of Claude Code, Codex CLI and OpenCode"
)]
#[command(group(clap::ArgGroup::new("mode").args(["once", "json", "csv", "doctor"])))]
pub struct Args {
    #[arg(long, help = "Print one dashboard frame")]
    once: bool,
    #[arg(long, help = "Print a JSON snapshot")]
    json: bool,
    #[arg(long, help = "Print the full timeline as CSV")]
    csv: bool,
    #[arg(long, help = "Show discovered accounts and sources")]
    doctor: bool,
    #[arg(long, help = "Use synthetic data")]
    demo: bool,
    #[arg(long, value_enum)]
    period: Option<Period>,
    #[arg(long, value_enum)]
    group: Option<Group>,
    #[arg(long, value_enum)]
    breakdown: Option<Group>,
    #[arg(long, value_enum)]
    metric: Option<Metric>,
    #[arg(long, help = "Filter by account label or id")]
    account: Option<String>,
    #[arg(long, value_enum)]
    theme: Option<Theme>,
    #[arg(long, help = "Refresh interval in seconds")]
    interval: Option<f64>,
    #[arg(long, help = "Override the archive database path")]
    archive: Option<PathBuf>,
    #[arg(long, help = "Keep the archive in memory")]
    no_archive: bool,
    #[arg(long, help = "Override the TOML configuration path")]
    config: Option<PathBuf>,
    #[arg(long, help = "Override the directory searched for agent homes")]
    home: Option<PathBuf>,
    #[arg(long, help = "IANA timezone for bucket boundaries")]
    tz: Option<String>,
    #[arg(long, help = "Frame width for --once")]
    width: Option<u16>,
    #[arg(long, help = "Frame height for --once")]
    height: Option<u16>,
    #[arg(long, value_enum, default_value_t)]
    color: Color,
    #[arg(long, overrides_with = "no_redact", action = ArgAction::SetTrue)]
    redact: bool,
    #[arg(long, overrides_with = "redact", action = ArgAction::SetTrue)]
    no_redact: bool,
    #[arg(
        long,
        conflicts_with = "no_provider_status",
        help = "Enable public provider status polling"
    )]
    provider_status: bool,
    #[arg(long, help = "Disable configured provider status polling")]
    no_provider_status: bool,
}

impl std::fmt::Debug for Color {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.to_possible_value().unwrap().get_name())
    }
}

pub struct Runtime {
    pub paths: Paths,
    pub config: Config,
    pub pricing: Pricing,
    pub data: Dataset,
    pub found: Discovery,
    pub report: Scan,
    pub archive_path: Option<PathBuf>,
    pub providers: Monitor,
    pub duplicates: Vec<(String, String, u64)>,
    env: Env,
    archive: Option<Archive>,
}

impl Runtime {
    fn load(args: &Args, env: Env, now: f64) -> Result<Self> {
        let home = args
            .home
            .clone()
            .or_else(|| {
                env.get("HOME")
                    .or_else(|| env.get("USERPROFILE"))
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| ".".into());
        let paths = Paths::new(home, &env);
        let config = if args.demo {
            Config::default()
        } else {
            load_config(args.config.as_deref(), &paths)?
        };
        let pricing = Pricing::from_config(&config)?;
        let archive_path = (!args.demo && !args.no_archive).then(|| {
            args.archive
                .clone()
                .unwrap_or_else(|| paths.data.join("tokenusage2/archive.sqlite"))
        });
        let archive = if args.demo {
            None
        } else {
            Some(Archive::open(archive_path.as_deref())?)
        };
        let providers = Monitor::new(
            provider_status_enabled(args, &config),
            Duration::from_secs_f64(config.provider_status.refresh_seconds),
            Duration::from_secs_f64(config.provider_status.timeout_seconds),
            fetch,
        );
        let mut runtime = Self {
            paths,
            config,
            pricing,
            found: Discovery::default(),
            report: Scan::default(),
            data: Dataset {
                accounts: vec![],
                events: vec![],
                quotas: vec![],
            },
            archive_path,
            duplicates: vec![],
            providers,
            env,
            archive,
        };
        runtime.refresh(now)?;
        Ok(runtime)
    }

    pub fn refresh(&mut self, now: f64) -> Result<()> {
        if let Some(archive) = &mut self.archive {
            self.found = discover(&self.paths, &self.env, &self.config, Path::new("/proc"));
            self.pricing.set_hints(&self.found.hints);
            self.report = scan(archive, &self.found.accounts, &self.paths, now)?;
            let indexed = archive.read_state()?;
            self.duplicates = indexed.copies;
            let mut accounts = self.found.accounts.clone();
            for record in indexed.accounts {
                if !accounts.iter().any(|a| a.id == record.id) {
                    accounts.push(record);
                }
            }
            self.data = Dataset {
                accounts,
                events: indexed.events,
                quotas: indexed.quotas,
            };
        } else {
            self.data = demo::dataset(now);
        }
        Ok(())
    }

    pub fn mode(&self) -> &'static str {
        if self.archive.is_none() {
            "DEMO"
        } else {
            "LIVE"
        }
    }

    pub fn doctor(&self, view: &View) -> Vec<String> {
        let where_ = self.archive_path.as_ref().map_or_else(
            || "in memory".into(),
            |path| display_path(path, &self.paths.home),
        );
        let mut lines = vec![
            "tokenUsage2 sources & reconciliation".into(),
            format!("Mode: {}  Archive: {where_}", self.mode()),
            format!(
                "{} account(s), {} usage record(s), {} source file(s)",
                self.data.accounts.len(),
                self.data.events.len(),
                self.report.files_seen
            ),
        ];
        for status in self.providers.statuses() {
            lines.push(format!(
                "{} {} · {} · {}",
                status.provider,
                status.health.name(),
                status.detail,
                status.url
            ));
        }
        for account in &self.data.accounts {
            let identity = account.identity.as_deref().map_or_else(
                || "—".into(),
                |id| if view.redact { mask(id) } else { id.into() },
            );
            let count = self
                .data
                .events
                .iter()
                .filter(|e| e.account == account.id)
                .count();
            lines.push(format!(
                "{} [{}] {} · {} · {identity} · {count} records",
                account.label,
                account.tool.name(),
                display_path(&account.home, &self.paths.home),
                account.origin
            ));
            for quota in self.data.quotas.iter().filter(|q| q.account == account.id) {
                lines.push(format!(
                    "  {} quota from {} · observed {}",
                    quota.window,
                    quota.source,
                    iso(Some(quota.observed_at), &TimeZone::UTC)
                        .unwrap_or_else(|| "unknown".into())
                ));
            }
            let scale = self.archive.as_ref().and_then(|archive| {
                meta(
                    &archive.connection,
                    &format!("statscache-scale:{}", account.id),
                )
                .ok()
                .flatten()
            });
            if let Some(summary) = reconcile::summary(
                account,
                &self.data.events,
                scale.as_deref(),
                &self.paths,
                &self.env,
            ) {
                lines.push(format!("  {summary}"));
            }
            for (_, owner, copied) in self
                .duplicates
                .iter()
                .filter(|(id, _, _)| id == &account.id)
            {
                lines.push(format!("  {copied} copied records counted under {owner}"));
            }
        }
        for hint in &self.found.hints {
            let models = hint.models.iter().cloned().collect::<Vec<_>>().join(", ");
            lines.push(format!(
                "{} · {} · {} · {}",
                hint.launcher, hint.label, models, hint.source
            ));
        }
        lines.extend(
            self.found
                .notes
                .iter()
                .chain(&self.report.problems)
                .cloned(),
        );
        if self.report.errors > 0 {
            lines.push(format!("{} malformed records skipped", self.report.errors));
        }
        lines
    }
}

fn provider_status_enabled(args: &Args, config: &Config) -> bool {
    let enabled =
        !args.no_provider_status && (args.provider_status || config.provider_status.enabled);
    enabled && !args.csv
}

pub fn now() -> f64 {
    crate::records::unix_seconds(Timestamp::now())
}

fn timezone(explicit: Option<&str>, env: &Env) -> Result<TimeZone> {
    if let Some(name) = explicit {
        return TimeZone::get(name).map_err(|_| anyhow::anyhow!("unknown time zone: {name}"));
    }
    let value = env.get("TZ").map(|name| name.trim_start_matches(':'));
    let found = value.and_then(|name| {
        if name.starts_with('/') {
            TimeZone::try_system_with_tz_env(Some(name.as_bytes())).ok()
        } else {
            TimeZone::get(name).ok()
        }
    });
    Ok(found
        .or_else(|| TimeZone::try_system_with_tz_env(None).ok())
        .unwrap_or(TimeZone::UTC))
}

fn factory(env: &Env) -> View {
    View {
        theme: if env.get("NO_COLOR").is_some_and(|s| !s.is_empty()) {
            Theme::Plain
        } else {
            Theme::Default
        },
        ..View::default()
    }
}

fn apply_flags(view: &mut View, args: &Args, factory: &View) {
    view.period = args.period.unwrap_or(view.period);
    view.group = args.group.unwrap_or(view.group);
    view.detail = args.breakdown.unwrap_or(view.detail);
    view.metric = args.metric.unwrap_or(view.metric);
    view.theme = args.theme.unwrap_or(if factory.theme == Theme::Plain {
        Theme::Plain
    } else {
        view.theme
    });
    if args.redact || args.no_redact {
        view.redact = args.redact;
    }
    view.interval = args.interval.unwrap_or(view.interval);
    view.account = args.account.clone().or_else(|| view.account.take());
}

fn account_names(accounts: &[Account]) -> String {
    let names = accounts
        .iter()
        .map(|account| account.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if names.is_empty() {
        "none".into()
    } else {
        names
    }
}

pub fn run(args: Args, env: Env) -> Result<()> {
    let tz = timezone(args.tz.as_deref(), &env)?;
    if args.interval.is_some_and(|n| !n.is_finite() || n <= 0.0) {
        bail!("--interval must be a finite positive number");
    }
    if args.width == Some(0) || args.height == Some(0) {
        bail!("--width and --height must be positive");
    }
    let interactive = !args.doctor && !args.once && !args.json && !args.csv;
    let factory = factory(&env);
    let time = now();
    let mut runtime = Runtime::load(&args, env, time)?;
    let mut view = if interactive {
        crate::terminal::load_preferences(&runtime.paths.state.join("tokenusage2/view.json"))
    } else {
        factory.clone()
    };
    apply_flags(&mut view, &args, &factory);
    if let Some(wanted) = &view.account {
        let found = runtime
            .data
            .accounts
            .iter()
            .find(|a| &a.id == wanted || &a.label == wanted);
        if found.is_none() && args.account.is_some() {
            bail!(
                "unknown account {wanted:?} (known: {})",
                account_names(&runtime.data.accounts),
            );
        }
        view.account = found.map(|a| a.id.clone());
    }
    if args.doctor || args.once || args.json {
        runtime.providers.wait();
    }
    if args.doctor {
        for line in runtime.doctor(&view) {
            println!("{}", crate::render::clean(&line));
        }
        return Ok(());
    }
    if interactive {
        if !(io::stdout().is_terminal() && io::stdin().is_terminal()) {
            bail!("the live dashboard needs a terminal; use --once, --json, --csv or --doctor");
        }
        return crate::terminal::run(runtime, view, factory, tz);
    }
    let (terminal_width, terminal_height) = crossterm::terminal::size().unwrap_or((160, 48));
    let width = args.width.unwrap_or(terminal_width);
    let height = args.height.unwrap_or(terminal_height);
    let bucket_width = args.once.then(|| crate::terminal::width_for_buckets(width));
    let snapshot = runtime.data.snapshot(
        &view,
        time,
        &tz,
        bucket_width,
        &runtime.pricing,
        &runtime.config.alerts,
    );
    let mut stdout = io::stdout().lock();
    if args.csv {
        snapshot.write_csv(&view, stdout, false)?;
    } else if args.json {
        write_json(stdout, &snapshot, &view, runtime.providers.statuses())?;
    } else {
        let color =
            args.color == Color::Always || (args.color == Color::Auto && stdout.is_terminal());
        if !color {
            view.theme = Theme::Plain;
        }
        let status = format!(
            "{} usage records · {} files read",
            runtime.data.events.len(),
            runtime.report.files_read
        );
        let frame = crate::render::render(
            &snapshot,
            &view,
            crate::render::Display {
                width,
                height,
                mode: runtime.mode(),
                status: &status,
                overlay: None,
                providers: runtime.providers.statuses(),
            },
        );
        write!(stdout, "{frame}")?;
    }
    Ok(())
}

fn write_json(
    mut out: impl Write,
    snapshot: &crate::snapshot::Snapshot,
    view: &View,
    statuses: &[crate::provider::Status],
) -> Result<()> {
    let statuses: Vec<_> = statuses
        .iter()
        .map(|status| status.json(&snapshot.tz))
        .collect();
    serde_json::to_writer_pretty(&mut out, &snapshot.json(view, &statuses))?;
    writeln!(out)?;
    Ok(())
}

#[cfg(test)]
#[path = "../tests/support/app.rs"]
mod tests;
