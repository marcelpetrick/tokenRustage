// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::projects::Projects;
use std::collections::{BTreeMap, BTreeSet};

use clap::ValueEnum;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::discovery::{Account, Alerts};
use crate::pricing::Pricing;
use crate::records::{Event, Quota, Usage, date_time};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    #[default]
    Day,
    Week,
    Month,
}

impl Period {
    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
    pub fn fallback(self) -> usize {
        match self {
            Self::Day => 30,
            Self::Week => 16,
            Self::Month => 12,
        }
    }
    fn start(self, day: Date) -> Date {
        match self {
            Self::Day => day,
            Self::Week => day - day.weekday().to_monday_zero_offset().days(),
            Self::Month => day.first_of_month(),
        }
    }
    fn earlier(self, start: Date, back: usize) -> Date {
        match self {
            Self::Day => start - (back as i64).days(),
            Self::Week => start - (back as i64).weeks(),
            Self::Month => start - (back as i64).months(),
        }
    }
    fn span(self, first: Date, last: Date) -> usize {
        let start = self.start(first);
        let last = self.start(last);
        1 + match self {
            Self::Day => (last.duration_since(start).as_secs() / 86_400) as usize,
            Self::Week => ((last.duration_since(start).as_secs() / 86_400) / 7) as usize,
            Self::Month => {
                ((i32::from(last.year()) - i32::from(start.year())) * 12 + last.month() as i32
                    - start.month() as i32) as usize
            }
        }
    }
    fn label(self, start: Date) -> String {
        match self {
            Self::Day => start.strftime("%a %d %b %Y").to_string(),
            Self::Week => format!(
                "week {} · {} - {}",
                start.iso_week_date().week(),
                start.strftime("%d %b"),
                (start + 6.days()).strftime("%d %b")
            ),
            Self::Month => start.strftime("%B %Y").to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    #[default]
    Account,
    Tool,
    Backend,
    Model,
    Project,
    Session,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Tool => "tool",
            Self::Backend => "backend",
            Self::Model => "model",
            Self::Project => "project",
            Self::Session => "session",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Metric {
    #[default]
    Total,
    Fresh,
    Output,
    Cost,
}

impl Metric {
    pub fn name(self) -> &'static str {
        match self {
            Self::Total => "total",
            Self::Fresh => "fresh",
            Self::Output => "output",
            Self::Cost => "cost",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Default,
    Midnight,
    Amber,
    Plain,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct View {
    pub period: Period,
    pub group: Group,
    pub metric: Metric,
    pub detail: Group,
    pub theme: Theme,
    pub palette: u64,
    pub redact: bool,
    pub heatmap: bool,
    pub interval: f64,
    pub account: Option<String>,
    #[serde(skip)]
    pub cursor: usize,
}

impl Default for View {
    fn default() -> Self {
        Self {
            period: Period::Day,
            group: Group::Account,
            metric: Metric::Total,
            detail: Group::Model,
            theme: Theme::Default,
            palette: 0,
            redact: false,
            heatmap: false,
            interval: 2.0,
            account: None,
            cursor: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Tally {
    pub calls: u64,
    #[serde(flatten)]
    pub usage: Usage,
    pub total: u64,
    pub cost: f64,
    pub unpriced: u64,
}

impl Tally {
    fn add(&mut self, usage: Usage, cost: Option<f64>) {
        self.calls += u64::from(usage.unsplit == 0);
        self.usage.input = self.usage.input.saturating_add(usage.input);
        self.usage.cache_read = self.usage.cache_read.saturating_add(usage.cache_read);
        self.usage.cache_write = self.usage.cache_write.saturating_add(usage.cache_write);
        self.usage.cache_write_1h = self
            .usage
            .cache_write_1h
            .saturating_add(usage.cache_write_1h);
        self.usage.output = self.usage.output.saturating_add(usage.output);
        self.usage.reasoning = self.usage.reasoning.saturating_add(usage.reasoning);
        self.usage.unsplit = self.usage.unsplit.saturating_add(usage.unsplit);
        self.total = self.total.saturating_add(usage.total());
        self.cost += cost.unwrap_or(0.0);
        self.unpriced = self.unpriced.saturating_add(if cost.is_some() {
            usage.unsplit
        } else {
            usage.total()
        });
    }

    pub fn fresh(&self) -> u64 {
        self.usage.input.saturating_add(self.usage.output)
    }

    pub fn cache_share(&self) -> f64 {
        let prompt =
            self.usage.input as f64 + self.usage.cache_read as f64 + self.usage.cache_write as f64;
        if prompt == 0.0 {
            0.0
        } else {
            self.usage.cache_read as f64 / prompt
        }
    }

    pub fn value(&self, metric: Metric) -> f64 {
        match metric {
            Metric::Total => self.total as f64,
            Metric::Fresh => self.fresh() as f64,
            Metric::Output => self.usage.output as f64,
            Metric::Cost => self.cost,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Totals {
    pub today: Tally,
    pub week: Tally,
    pub month: Tally,
    pub all: Tally,
}

impl Totals {
    fn add(&mut self, usage: Usage, cost: Option<f64>, day: Date, today: Date) {
        self.all.add(usage, cost);
        if day >= Period::Month.start(today) {
            self.month.add(usage, cost);
        }
        if day >= Period::Week.start(today) {
            self.week.add(usage, cost);
        }
        if day >= today {
            self.today.add(usage, cost);
        }
    }
}

#[derive(Serialize)]
pub struct Bucket {
    pub start: Date,
    pub label: String,
    pub total: Tally,
    pub cache_share: f64,
    pub groups: BTreeMap<String, Tally>,
}

#[derive(Serialize)]
pub struct Breakdown {
    pub name: String,
    pub extra: String,
    #[serde(flatten)]
    pub tally: Tally,
    #[serde(skip)]
    first: f64,
    #[serde(skip)]
    last: f64,
}

pub struct Row {
    pub account: Account,
    pub totals: Totals,
    pub last: Option<f64>,
    pub quotas: Vec<Quota>,
    pub rate: Tally,
    pub hourly: [u64; 24],
}

pub struct Snapshot {
    pub now: f64,
    pub tz: TimeZone,
    pub totals: Totals,
    pub rate: Tally,
    pub accounts: Vec<Row>,
    pub buckets: Vec<Bucket>,
    pub breakdown: Vec<Breakdown>,
    pub recent: Vec<Event>,
    pub recent_projects: BTreeMap<String, String>,
    pub heatmap: [[u64; 24]; 7],
    pub selected: usize,
    pub span: usize,
    pub alerts: Vec<(String, String)>,
}

pub struct Dataset {
    pub accounts: Vec<Account>,
    pub events: Vec<Event>,
    pub quotas: Vec<Quota>,
}

pub fn iso(ts: Option<f64>, tz: &TimeZone) -> Option<String> {
    ts.filter(|value| *value != 0.0)
        .and_then(date_time)
        .map(|d| {
            d.to_zoned_datetime(tz.clone())
                .strftime("%Y-%m-%dT%H:%M:%S%:z")
                .to_string()
        })
}

pub fn mask(identity: &str) -> String {
    let Some((person, domain)) = identity.split_once('@') else {
        return identity.into();
    };
    let local = person.chars().take(1).collect::<String>();
    if let Some((head, tld)) = domain.rsplit_once('.') {
        let host = head
            .chars()
            .next()
            .map_or_else(String::new, |ch| format!("{ch}…"));
        format!("{local}…@{host}.{tld}")
    } else {
        format!("{local}…@{domain}")
    }
}

fn session_prefix(session: &str) -> String {
    if session.is_empty() {
        "-".into()
    } else {
        session.chars().take(8).collect()
    }
}

type SessionKeys<'a> = BTreeMap<(&'a str, String), BTreeSet<&'a str>>;

fn group_key(
    event: &Event,
    group: Group,
    names: &BTreeMap<&str, String>,
    pricing: &Pricing,
    projects: &Projects,
    sessions: &SessionKeys<'_>,
) -> String {
    match group {
        Group::Account => names
            .get(event.account.as_str())
            .cloned()
            .unwrap_or_else(|| event.account.clone()),
        Group::Tool => event.tool.name().into(),
        Group::Backend => pricing.backend(event).into(),
        Group::Model => event.model.clone(),
        Group::Project => projects.label(&event.project).into(),
        Group::Session => {
            let project = projects.label(&event.project);
            let short = session_prefix(&event.session);
            let key = (project, short);
            let display = if sessions.get(&key).is_some_and(|ids| ids.len() > 1) {
                if event.session.is_empty() {
                    "(no session)"
                } else {
                    &event.session
                }
            } else {
                &key.1
            };
            format!("{project} · {display}")
        }
    }
}

fn usage_value(usage: Usage, metric: Metric) -> u64 {
    match metric {
        Metric::Fresh => usage.input.saturating_add(usage.output),
        Metric::Output => usage.output,
        _ => usage.total(),
    }
}

impl Dataset {
    pub fn snapshot(
        &self,
        view: &View,
        now: f64,
        tz: &TimeZone,
        width: Option<usize>,
        pricing: &Pricing,
        settings: &Alerts,
    ) -> Snapshot {
        let today = date_time(now).unwrap().to_zoned_datetime(tz.clone()).date();
        let wanted = |id: &str| view.account.as_deref().is_none_or(|account| account == id);
        let mut label_counts = BTreeMap::new();
        for row in &self.accounts {
            *label_counts.entry(&row.label).or_insert(0_u32) += 1;
        }
        let names = self
            .accounts
            .iter()
            .map(|account| {
                let name = if label_counts[&account.label] == 1 {
                    account.label.clone()
                } else {
                    format!("{} [{}]", account.label, account.id)
                };
                (account.id.as_str(), name)
            })
            .collect();
        let mut snapshot = Snapshot {
            now,
            tz: tz.clone(),
            totals: Totals::default(),
            rate: Tally::default(),
            accounts: self
                .accounts
                .iter()
                .filter(|a| wanted(&a.id))
                .map(|a| Row {
                    account: a.clone(),
                    totals: Totals::default(),
                    last: None,
                    quotas: self
                        .quotas
                        .iter()
                        .filter(|q| q.account == a.id)
                        .cloned()
                        .collect(),
                    rate: Tally::default(),
                    hourly: [0; 24],
                })
                .collect(),
            buckets: Vec::new(),
            breakdown: Vec::new(),
            recent: Vec::new(),
            recent_projects: BTreeMap::new(),
            heatmap: [[0; 24]; 7],
            selected: 0,
            span: 0,
            alerts: Vec::new(),
        };
        let row_ids: BTreeMap<_, _> = snapshot
            .accounts
            .iter()
            .enumerate()
            .map(|(i, row)| (row.account.id.clone(), i))
            .collect();
        let visible = self
            .events
            .iter()
            .filter(|event| event.ts <= now && wanted(&event.account));
        let count =
            visible
                .clone()
                .find_map(|e| date_time(e.ts))
                .map_or(view.period.fallback(), |when| {
                    view.period
                        .span(when.to_zoned_datetime(tz.clone()).date(), today)
                });
        let count = if width.is_some() {
            count.max(match view.period {
                Period::Day => 14,
                Period::Week => 8,
                Period::Month => 6,
            })
        } else {
            count
        };
        snapshot.span = count;
        let length = width.map_or(count, |size| count.min(size.max(1)));
        let cursor = view.cursor.min(count - 1);
        let window_back = if cursor < length {
            0
        } else {
            cursor + 1 - length
        };
        snapshot.selected = length - 1 - (cursor - window_back);
        let current = view.period.start(today);
        for back in (window_back..window_back + length).rev() {
            let start = view.period.earlier(current, back);
            snapshot.buckets.push(Bucket {
                start,
                label: view.period.label(start),
                total: Tally::default(),
                cache_share: 0.0,
                groups: BTreeMap::new(),
            });
        }
        let projects = Projects::new(
            self.events.iter().map(|event| event.project.as_str()),
            &std::env::temp_dir(),
        );
        let mut sessions = SessionKeys::new();
        if view.group == Group::Session || view.detail == Group::Session {
            let first = snapshot.buckets[0].start;
            let last = snapshot.buckets.last().unwrap().start;
            for event in visible.clone() {
                if let Some(time) = date_time(event.ts) {
                    let day = view.period.start(time.to_zoned_datetime(tz.clone()).date());
                    if (first..=last).contains(&day) {
                        let key = (
                            projects.label(&event.project),
                            session_prefix(&event.session),
                        );
                        sessions.entry(key).or_default().insert(&event.session);
                    }
                }
            }
        }
        let mut detail = BTreeMap::new();
        let mut active_minutes = BTreeMap::<i64, u64>::new();
        for event in visible {
            let Some(time) = date_time(event.ts) else {
                continue;
            };
            let time = time.to_zoned_datetime(tz.clone());
            let day = time.date();
            let usage = event.usage;
            let cost = pricing.estimate(event);
            let age = now - event.ts;
            let known = usage.unsplit == 0;
            snapshot.totals.add(usage, cost, day, today);
            if let Some(&index) = row_ids.get(&event.account) {
                let row = &mut snapshot.accounts[index];
                row.totals.add(usage, cost, day, today);
                if known {
                    row.last = Some(event.ts);
                    if age < 86_400.0 {
                        let hours = 23 - (age / 3600.0) as usize;
                        row.hourly[hours] =
                            row.hourly[hours].saturating_add(usage_value(usage, view.metric));
                    }
                    if age <= 300.0 {
                        row.rate.add(usage, None);
                    }
                }
            }
            if known {
                if age <= 300.0 {
                    snapshot.rate.add(usage, None);
                } else if age <= 7.0 * 86_400.0 {
                    let tally = active_minutes
                        .entry((event.ts / 60.0).floor() as i64)
                        .or_default();
                    *tally = tally.saturating_add(usage.total());
                }
                if (today.duration_since(day).as_secs() / 86_400) < 28 {
                    let slot = &mut snapshot.heatmap
                        [day.weekday().to_monday_zero_offset() as usize]
                        [time.hour() as usize];
                    *slot = slot.saturating_add(usage_value(usage, view.metric));
                }
            }
            let start = view.period.start(day);
            if let Ok(index) = snapshot
                .buckets
                .binary_search_by_key(&start, |bucket| bucket.start)
            {
                let bucket = &mut snapshot.buckets[index];
                bucket.total.add(usage, cost);
                bucket
                    .groups
                    .entry(group_key(
                        event, view.group, &names, pricing, &projects, &sessions,
                    ))
                    .or_default()
                    .add(usage, cost);
                if index == snapshot.selected {
                    let name = group_key(event, view.detail, &names, pricing, &projects, &sessions);
                    let extra = match view.detail {
                        Group::Model => pricing.backend(event),
                        Group::Account => event.tool.name(),
                        _ => "",
                    };
                    let row = detail.entry((name.clone(), extra)).or_insert(Breakdown {
                        name,
                        extra: extra.into(),
                        tally: Tally::default(),
                        first: event.ts,
                        last: event.ts,
                    });
                    row.last = event.ts;
                    row.tally.add(usage, cost);
                }
            }
        }
        snapshot.recent = self
            .events
            .iter()
            .rev()
            .filter(|e| e.ts <= now && wanted(&e.account) && e.usage.unsplit == 0)
            .take(16)
            .cloned()
            .collect();
        snapshot.recent_projects = snapshot
            .recent
            .iter()
            .map(|event| (event.project.clone(), projects.label(&event.project).into()))
            .collect();
        for bucket in &mut snapshot.buckets {
            bucket.cache_share = round(bucket.total.cache_share(), 10_000.0);
        }
        snapshot.breakdown = detail
            .into_values()
            .map(|mut row| {
                if view.detail == Group::Session {
                    let clock = |ts| {
                        date_time(ts)
                            .unwrap()
                            .to_zoned_datetime(tz.clone())
                            .strftime("%H:%M")
                            .to_string()
                    };
                    row.extra = format!("{} → {}", clock(row.first), clock(row.last));
                }
                row
            })
            .collect();
        snapshot.breakdown.sort_by(|a, b| {
            b.tally
                .value(view.metric)
                .total_cmp(&a.tally.value(view.metric))
                .then_with(|| a.name.cmp(&b.name))
        });
        snapshot.alerts = alerts(&snapshot, settings, active_minutes);
        snapshot
    }
}

fn round(value: f64, scale: f64) -> f64 {
    (value * scale).round_ties_even() / scale
}

pub fn compact(value: f64) -> String {
    for (unit, threshold) in [("T", 1e12), ("G", 1e9), ("M", 1e6), ("K", 1e3)] {
        if value.abs() >= threshold {
            return format!("{:.1}{unit}", value / threshold);
        }
    }
    format!("{value:.0}")
}

fn rolled(quota: &Quota, now: f64) -> bool {
    quota.resets_at.is_some_and(|reset| reset <= now)
}

fn alerts(
    snapshot: &Snapshot,
    settings: &Alerts,
    active_minutes: BTreeMap<i64, u64>,
) -> Vec<(String, String)> {
    let mut result = Vec::new();
    for row in &snapshot.accounts {
        for quota in &row.quotas {
            if !rolled(quota, snapshot.now) && quota.used_percent >= settings.quota_percent {
                let reset = quota
                    .resets_at
                    .map_or("open".into(), |ts| format!("{:.0}", ts.trunc()));
                result.push((
                    format!("quota:{}:{}:{reset}", row.account.id, quota.window),
                    format!(
                        "{} {} quota at {:.0}%",
                        row.account.label, quota.window, quota.used_percent
                    ),
                ));
            }
        }
    }
    let mut rates: Vec<_> = active_minutes.into_values().collect();
    rates.sort_unstable();
    let typical = if rates.is_empty() {
        0.0
    } else {
        (rates[rates.len() / 2] as f64 + rates[(rates.len() - 1) / 2] as f64) / 2.0
    };
    let rate = snapshot.rate.total as f64 / 5.0;
    if rate > settings.burn_floor.max(settings.burn_factor * typical) {
        let mut message = format!(
            "total-token burn {} tok/min (5m avg, incl cache)",
            compact(rate)
        );
        if typical > 0.0 {
            use std::fmt::Write;
            let _ = write!(
                message,
                ", {:.0}x the typical {}",
                rate / typical,
                compact(typical)
            );
        }
        result.push((
            format!("burn:{}", (snapshot.now / 900.0).floor() as i64),
            message,
        ));
    }
    result
}

impl Snapshot {
    pub fn json(&self, view: &View, provider_status: &[Value]) -> Value {
        let rows: Vec<_> = self.accounts.iter().map(|row| {
            let a = &row.account;
            let identity = if view.redact { Some(mask(a.identity.as_deref().unwrap_or_default())) } else { a.identity.clone() };
            let quotas: Vec<_> = row.quotas.iter().map(|q| {
                let rolled = rolled(q, self.now);
                json!({"window":q.window, "used_percent": (!rolled).then_some(q.used_percent), "rolled":rolled,
                    "resets_at":iso(q.resets_at.filter(|_| !rolled), &self.tz), "observed_at":iso(Some(q.observed_at), &self.tz), "source":q.source})
            }).collect();
            json!({"id":a.id, "label":a.label, "tool":a.tool, "identity":identity, "plan":a.plan,
                "running":a.running, "archived":a.origin == "archive", "last_request":iso(row.last,&self.tz),
                "today":row.totals.today,"week":row.totals.week,"month":row.totals.month,"all":row.totals.all,"quotas":quotas})
        }).collect();
        let u = self.rate.usage;
        let tokens = BTreeMap::from([
            ("input", u.input),
            ("cache_read", u.cache_read),
            ("cache_write", u.cache_write),
            ("output", u.output),
            ("reasoning", u.reasoning),
            ("fresh", self.rate.fresh()),
            ("total", self.rate.total),
        ]);
        let per_minute: BTreeMap<_, _> = tokens
            .iter()
            .map(|(k, v)| (*k, round(*v as f64 / 5.0, 10.0)))
            .collect();
        json!({"generated_at":iso(Some(self.now),&self.tz), "period":view.period,"group":view.group,"metric":view.metric,
            "totals":self.totals,"rate_tokens_per_minute":per_minute["total"],"fresh_rate_tokens_per_minute":per_minute["fresh"],
            "rate":{"window_seconds":300,"requests":self.rate.calls,"tokens":tokens,"tokens_per_minute":per_minute},
            "provider_status":provider_status, "accounts":rows,"buckets":self.buckets,
            "breakdown":{"bucket": self.buckets[self.selected].label, "by":view.detail, "rows":self.breakdown},
            "alerts":self.alerts.iter().map(|(_, text)| text).collect::<Vec<_>>()})
    }

    pub fn write_csv(
        &self,
        view: &View,
        out: impl std::io::Write,
        detail: bool,
    ) -> csv::Result<()> {
        let mut out = csv::WriterBuilder::new()
            .terminator(csv::Terminator::Any(b'\n'))
            .from_writer(out);
        let tail = [
            "calls",
            "input",
            "cache_read",
            "cache_write",
            "cache_write_1h",
            "output",
            "reasoning",
            "unsplit",
            "total",
            "cost",
            "unpriced",
        ];
        let write = |mut fields: Vec<String>, tally: &Tally| {
            let u = tally.usage;
            let cost = round(tally.cost, 1_000_000.0);
            let cost = if cost.fract() == 0.0 {
                format!("{cost:.1}")
            } else {
                cost.to_string()
            };
            fields.extend(
                [
                    tally.calls,
                    u.input,
                    u.cache_read,
                    u.cache_write,
                    u.cache_write_1h,
                    u.output,
                    u.reasoning,
                    u.unsplit,
                    tally.total,
                ]
                .map(|n| n.to_string()),
            );
            fields.extend([cost, tally.unpriced.to_string()]);
            fields
        };
        if detail {
            out.write_record(
                ["bucket_start", "bucket", "breakdown_by", "name", "extra"]
                    .into_iter()
                    .chain(tail),
            )?;
            let bucket = &self.buckets[self.selected];
            for row in &self.breakdown {
                out.write_record(write(
                    vec![
                        bucket.start.to_string(),
                        bucket.label.clone(),
                        view.detail.name().into(),
                        row.name.clone(),
                        row.extra.clone(),
                    ],
                    &row.tally,
                ))?;
            }
        } else {
            out.write_record(
                ["period", "bucket_start", "bucket", "group_by", "group"]
                    .into_iter()
                    .chain(tail),
            )?;
            for bucket in &self.buckets {
                for (group, tally) in &bucket.groups {
                    out.write_record(write(
                        vec![
                            view.period.name().into(),
                            bucket.start.to_string(),
                            bucket.label.clone(),
                            view.group.name().into(),
                            group.clone(),
                        ],
                        tally,
                    ))?;
                }
            }
        }
        Ok(out.flush()?)
    }
}
