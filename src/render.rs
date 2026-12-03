// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ratatui_core::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
};

use unicode_width::UnicodeWidthStr;

use crate::provider::{Health, Status};
use crate::records::date_time;
use crate::snapshot::{Group, Metric, Period, Row, Snapshot, Tally, Theme, View, compact, mask};

const COLORS: [u8; 20] = [
    45, 80, 207, 220, 111, 209, 157, 141, 215, 87, 203, 75, 118, 179, 105, 121, 218, 228, 81, 166,
];
const BARS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const DIM: u8 = 245;
const BASE: u8 = 252;
const BRIGHT: u8 = 255;

struct Canvas {
    buffer: Buffer,
    theme: Theme,
    width: u16,
    height: u16,
}

impl Canvas {
    fn new(width: u16, height: u16, theme: Theme) -> Self {
        Self {
            buffer: Buffer::empty(Rect::new(0, 0, width, height)),
            theme,
            width,
            height,
        }
    }

    fn put(&mut self, x: u16, y: u16, text: &str, width: u16, color: u8) {
        if x >= self.width || y >= self.height || width == 0 {
            return;
        }
        let text = clean(text);
        self.buffer.set_stringn(
            x,
            y,
            text,
            usize::from(width.min(self.width - x)),
            Style::default().fg(Color::Indexed(color)),
        );
    }

    fn frame(&mut self, rect: Rect, title: &str) {
        let Rect {
            x,
            y,
            width,
            height,
        } = rect;
        if width < 4 || height < 2 {
            return;
        }
        let rule = "─".repeat(usize::from(width - 2));
        self.put(x, y, &format!("╭{rule}╮"), width, DIM);
        self.put(x, y + height - 1, &format!("╰{rule}╯"), width, DIM);
        for at in y + 1..y + height - 1 {
            self.put(x, at, "│", 1, DIM);
            self.put(x + width - 1, at, "│", 1, DIM);
        }
        self.put(x + 2, y, &format!(" {title} "), width - 4, BRIGHT);
    }

    fn finish(self) -> String {
        let mut frame = String::new();
        let style = match self.theme {
            Theme::Default => Some(234),
            Theme::Midnight => Some(233),
            Theme::Amber => Some(235),
            Theme::Plain => None,
        };
        let mut previous = Color::Reset;
        for row in 0..self.height {
            if let Some(background) = style {
                let _ = write!(frame, "\x1b[0;48;5;{background}m");
            }
            let mut column = 0;
            while column < self.width {
                let cell = &self.buffer[(column, row)];
                let foreground = cell.fg;
                if style.is_some() && (foreground != previous || column == 0) {
                    if let Color::Indexed(index) = foreground {
                        let index = if self.theme == Theme::Amber && index >= 234 {
                            if index == DIM { 179 } else { 222 }
                        } else {
                            index
                        };
                        let _ = write!(frame, "\x1b[38;5;{index}m");
                    } else {
                        frame.push_str("\x1b[39m");
                    }
                    previous = foreground;
                }
                frame.push_str(cell.symbol());
                column += cell.symbol().width().max(1) as u16;
            }
            if style.is_some() {
                frame.push_str("\x1b[0m");
            }
            frame.push('\n');
        }
        frame
    }
}

pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            !ch.is_control() && !matches!(*ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn color(position: usize, palette: u64) -> u8 {
    // All strides are coprime to twenty, so every palette uses all colours once.
    let stride = [1, 3, 7, 9, 11, 13, 17, 19][(palette as usize / COLORS.len()) % 8];
    COLORS[(position * stride + palette as usize % 20) % 20]
}

fn columns(canvas: &mut Canvas, rect: Rect, row: u16, values: &[(&str, u16)], color: u8) {
    let mut x = rect.x + 2;
    let end = rect.x + rect.width - 1;
    let available = end.saturating_sub(x);
    let mut widths: Vec<_> = values.iter().map(|(_, width)| *width).collect();
    let mut required = widths.iter().sum::<u16>() + (widths.len() as u16).saturating_sub(1);
    while required > available {
        let Some(width) = widths.iter_mut().filter(|width| **width > 5).max() else {
            break;
        };
        *width -= 1;
        required -= 1;
    }
    for ((text, _), width) in values.iter().zip(widths) {
        if x >= end {
            break;
        }
        canvas.put(x, row, text, width.min(end - x), color);
        x += width + 1;
    }
}

fn fixed_columns(canvas: &mut Canvas, rect: Rect, row: u16, values: &[(&str, u16)], color: u8) {
    let mut x = rect.x + 2;
    let end = rect.x + rect.width - 1;
    for &(text, width) in values {
        if x >= end {
            break;
        }
        canvas.put(x, row, text, width.min(end - x), color);
        x += width + 1;
    }
}

fn duration(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0) as u64;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h{:02}m", minutes / 60, minutes % 60),
        _ => format!("{}d{:02}h", minutes / 1440, minutes / 60 % 24),
    }
}

fn money(tally: &Tally) -> String {
    if tally.unpriced != 0 && tally.cost == 0.0 {
        return "—".into();
    }
    let marker = if tally.unpriced != 0 { "≥" } else { "" };
    format!("{marker}${:.2}", tally.cost)
}

fn amount(tally: &Tally, metric: Metric) -> String {
    if metric == Metric::Cost {
        money(tally)
    } else {
        compact(tally.value(metric))
    }
}

fn quota(row: &Row, id: &str, now: f64) -> (String, u8) {
    let Some(q) = row.quotas.iter().find(|q| q.window == id) else {
        return ("—".into(), DIM);
    };
    if q.resets_at.is_some_and(|reset| reset <= now) {
        return ("░░░░░░░░ ?% reset".into(), DIM);
    }
    let percent = q.used_percent;
    let slots = (percent.clamp(0.0, 100.0) / 12.5).round() as usize;
    let reset = q.resets_at.map_or("—".into(), |ts| duration(ts - now));
    let value = format!(
        "{}{} {:>3.0}% {reset}",
        "█".repeat(slots),
        "░".repeat(8 - slots),
        percent
    );
    (
        value,
        if now - q.observed_at > 3600.0 {
            DIM
        } else if percent >= 90.0 {
            203
        } else {
            80
        },
    )
}

fn accounts(canvas: &mut Canvas, rect: Rect, snapshot: &Snapshot, view: &View) {
    let wide = rect.width >= 124;
    canvas.frame(
        rect,
        &format!(
            "Accounts · {} found · {} running",
            snapshot.accounts.len(),
            snapshot
                .accounts
                .iter()
                .map(|r| r.account.running)
                .sum::<u32>()
        ),
    );
    let name_width = if wide { 31 } else { 13 };
    let spark_width = if wide { 20 } else { 8 };
    fixed_columns(
        canvas,
        rect,
        rect.y + 1,
        &[
            ("Account", name_width),
            ("Plan", 9),
            ("Today", 7),
            ("Week", 7),
            ("Month", 7),
            ("All", 7),
            ("Last 24h", spark_width),
            ("5h quota", 18),
            ("Weekly quota", 19),
            ("Idle", 7),
            ("incl/m", 7),
            ("fresh/m", 7),
        ],
        DIM,
    );
    for (index, row) in snapshot
        .accounts
        .iter()
        .take(usize::from(rect.height.saturating_sub(3)))
        .enumerate()
    {
        let y = rect.y + 2 + index as u16;
        let account = &row.account;
        let marker = if account.running > 0 {
            "●"
        } else if account.origin == "archive" {
            "○"
        } else {
            "·"
        };
        let identity = account
            .identity
            .as_deref()
            .map(|name| if view.redact { mask(name) } else { name.into() });
        let label = if wide {
            format!(
                "{marker} {:<12} {}",
                account.label,
                identity.as_deref().unwrap_or("")
            )
        } else {
            format!("{marker} {}", account.label)
        };
        let width = usize::from(spark_width);
        let peak = row.hourly.iter().max().copied().unwrap_or(0).max(1);
        let spark: String = row
            .hourly
            .iter()
            .skip(24 - width)
            .map(|t| BARS[((8.0 * *t as f64 / peak as f64).ceil() as usize).min(8)])
            .collect();
        let idle = row
            .last
            .map_or_else(|| "—".into(), |ts| duration(snapshot.now - ts));
        let texts = [
            (label.as_str(), name_width),
            (account.plan.as_deref().unwrap_or("—"), 9),
            (&amount(&row.totals.today, view.metric), 7),
            (&amount(&row.totals.week, view.metric), 7),
            (&amount(&row.totals.month, view.metric), 7),
            (&amount(&row.totals.all, view.metric), 7),
            (&spark, width as u16),
        ];
        fixed_columns(canvas, rect, y, &texts, color(index, view.palette));
        let mut x = rect.x + 2 + texts.iter().map(|(_, width)| width + 1).sum::<u16>();
        for (window, width) in [("5h", 18), ("week", 19)] {
            if x + width >= rect.x + rect.width {
                break;
            }
            let (value, shade) = quota(row, window, snapshot.now);
            canvas.put(x, y, &value, width, shade);
            x += width + 1;
        }
        let end = rect.x + rect.width - 1;
        for (field, width) in [
            (idle, 7),
            (compact(row.rate.total as f64 / 5.0), 7),
            (compact(row.rate.fresh() as f64 / 5.0), 7),
        ] {
            if x >= end {
                break;
            }
            canvas.put(x, y, &field, width.min(end - x), BASE);
            x += width + 1;
        }
    }
}

fn timeline(
    canvas: &mut Canvas,
    rect: Rect,
    snapshot: &Snapshot,
    view: &View,
) -> BTreeMap<String, u8> {
    let metric_name = match view.metric {
        Metric::Total => "all tokens incl. cache",
        Metric::Fresh => "fresh input + output",
        Metric::Output => "output tokens",
        Metric::Cost => "standard-rate estimate (USD)",
    };
    canvas.frame(
        rect,
        &format!(
            "Timeline · {} · {} · {} | {metric_name}",
            view.period.name(),
            view.group.name(),
            view.metric.name()
        ),
    );
    let body = rect.height.saturating_sub(5);
    let mut weights = BTreeMap::new();
    for bucket in &snapshot.buckets {
        for (name, tally) in &bucket.groups {
            *weights.entry(name.as_str()).or_insert(0.0) += tally.value(view.metric);
        }
    }
    let mut series: Vec<_> = weights.into_iter().collect();
    series.sort_by(|(a, x), (b, y)| y.total_cmp(x).then_with(|| a.cmp(b)));
    let shades = series
        .iter()
        .enumerate()
        .map(|(i, (key, _))| ((*key).to_owned(), color(i, view.palette)))
        .collect();
    if body == 0 {
        return shades;
    }
    let max = snapshot
        .buckets
        .iter()
        .map(|bucket| bucket.total.value(view.metric))
        .fold(0.0, f64::max)
        .max(1.0);
    let label = if view.metric == Metric::Cost {
        format!("${max:.1}")
    } else {
        compact(max)
    };
    canvas.put(rect.x + 2, rect.y + 1, &label, 7, DIM);
    canvas.put(rect.x + 2, rect.y + body, "0", 7, DIM);
    let left = rect.x + 10;
    let bottom = rect.y + body;
    let step =
        (usize::from(rect.width.saturating_sub(12)) / snapshot.buckets.len().max(1)).max(1) as u16;
    for (index, bucket) in snapshot.buckets.iter().enumerate() {
        let x = left + (index as u16).saturating_mul(step);
        if x + 1 >= rect.x + rect.width {
            break;
        }
        let scale = 8.0 * f64::from(body) / max;
        let mut previous = 0.0;
        for &(name, _) in &series {
            let Some(tally) = bucket.groups.get(name) else {
                continue;
            };
            let value = tally.value(view.metric);
            let start = (previous * scale).round() as usize;
            previous += value;
            let end = ((previous * scale).round() as usize).min(usize::from(body) * 8);
            for unit in start / 8..end.div_ceil(8) {
                let level = (end - unit * 8).min(8);
                let mut symbol = BARS[level];
                let unsplit = (tally.usage.unsplit as f64 * scale).round() as usize;
                if view.metric == Metric::Total
                    && tally.usage.unsplit > 0
                    && end.saturating_sub(unit * 8) <= unsplit + 7
                {
                    symbol = '▒';
                }
                canvas.put(
                    x,
                    bottom - unit as u16,
                    &symbol
                        .to_string()
                        .repeat(usize::from(step.min(3).saturating_sub(1).max(1))),
                    step.min(3),
                    shades[name],
                );
            }
        }
        if view.metric != Metric::Total && bucket.total.usage.unsplit > 0 {
            canvas.put(x, bottom, "░", 1, DIM);
        }
        let date = match view.period {
            Period::Day => bucket.start.strftime("%d").to_string(),
            Period::Week => format!("W{:02}", bucket.start.iso_week_date().week()),
            Period::Month => bucket.start.strftime("%b").to_string(),
        };
        let selected = snapshot.selected == index;
        if step >= 3 || index % 3 == 0 || selected {
            canvas.put(
                x,
                bottom + 1,
                &date,
                step.max(2).min(rect.x + rect.width - 1 - x),
                if selected { 220 } else { DIM },
            );
        }
        let reuse = BARS[((bucket.cache_share * 8.0).ceil() as usize).min(8)];
        canvas.put(x, bottom + 2, &reuse.to_string(), 1, DIM);
    }
    canvas.put(rect.x + 2, bottom + 2, "cache%", 7, DIM);
    let mut x = rect.x + 2;
    for (name, value) in series {
        if value == 0.0 || x >= rect.x + rect.width - 2 {
            continue;
        }
        let text = format!("■ {name}");
        let width = text.chars().count().min(24) as u16;
        canvas.put(
            x,
            bottom + 3,
            &text,
            width.min(rect.x + rect.width - 2 - x),
            shades[name],
        );
        x += width + 2;
    }
    shades
}

fn breakdown(
    canvas: &mut Canvas,
    rect: Rect,
    snapshot: &Snapshot,
    view: &View,
    shades: &BTreeMap<String, u8>,
) {
    let selected = &snapshot.buckets[snapshot.selected];
    canvas.frame(
        rect,
        &format!(
            "{} · by {} · {:.0}% cache read",
            selected.label,
            view.detail.name(),
            selected.cache_share * 100.0
        ),
    );
    columns(
        canvas,
        rect,
        rect.y + 1,
        &[
            (view.detail.name(), 18),
            ("Route / Time", 13),
            ("Calls", 6),
            ("Input", 6),
            ("Cache R", 7),
            ("Cache W", 7),
            ("Output", 6),
            ("Total", 7),
            ("Cost", 8),
            ("Share", 6),
        ],
        DIM,
    );
    for (i, row) in snapshot
        .breakdown
        .iter()
        .take(rect.height.saturating_sub(3) as usize)
        .enumerate()
    {
        let tally = &row.tally;
        let u = tally.usage;
        let share = tally.value(view.metric) / selected.total.value(view.metric).max(1e-12);
        let shade = if view.group == view.detail {
            shades.get(&row.name).copied().unwrap_or(BASE)
        } else if view.detail == Group::Model && view.group == Group::Backend {
            shades.get(&row.extra).copied().unwrap_or(BASE)
        } else {
            BASE
        };
        columns(
            canvas,
            rect,
            rect.y + 2 + i as u16,
            &[
                (&row.name, 18),
                (&row.extra, 13),
                (&tally.calls.to_string(), 6),
                (&compact(u.input as f64), 6),
                (&compact(u.cache_read as f64), 7),
                (&compact(u.cache_write as f64), 7),
                (&compact(u.output as f64), 6),
                (&compact(tally.total as f64), 7),
                (&money(tally), 8),
                (&format!("{:.0}%", share * 100.0), 6),
            ],
            shade,
        );
    }
}

fn activity(canvas: &mut Canvas, rect: Rect, snapshot: &Snapshot, view: &View) {
    if view.heatmap {
        canvas.frame(rect, "Heatmap · last 4 weeks");
        let peak = snapshot
            .heatmap
            .iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0)
            .max(1);
        let step = if rect.width >= 58 { " " } else { "" };
        canvas.put(
            rect.x + 6,
            rect.y + 1,
            &["00", "06", "12", "18"].join(&" ".repeat(if step.is_empty() { 4 } else { 10 })),
            rect.width - 8,
            DIM,
        );
        for (day, hours) in snapshot
            .heatmap
            .iter()
            .enumerate()
            .take(rect.height.saturating_sub(3) as usize)
        {
            let values = hours
                .iter()
                .map(|n| {
                    ['·', '░', '▒', '▓', '█']
                        [((4.0 * *n as f64 / peak as f64).ceil() as usize).min(4)]
                    .to_string()
                })
                .collect::<Vec<_>>()
                .join(step);
            columns(
                canvas,
                rect,
                rect.y + 2 + day as u16,
                &[
                    (["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][day], 3),
                    (&values, rect.width - 7),
                ],
                80,
            );
        }
    } else {
        canvas.frame(rect, "Live feed · newest first");
        columns(
            canvas,
            rect,
            rect.y + 1,
            &[
                ("Time", 8),
                ("Model", 16),
                ("Project", 13),
                ("Input", 7),
                ("Cache", 7),
                ("Output", 7),
                ("Total", 7),
            ],
            DIM,
        );
        for (i, event) in snapshot
            .recent
            .iter()
            .take(rect.height.saturating_sub(3) as usize)
            .enumerate()
        {
            let clock = date_time(event.ts)
                .unwrap()
                .to_zoned_datetime(snapshot.tz.clone())
                .strftime("%H:%M:%S")
                .to_string();
            let u = event.usage;
            columns(
                canvas,
                rect,
                rect.y + 2 + i as u16,
                &[
                    (&clock, 8),
                    (&event.model, 16),
                    (snapshot.recent_projects[&event.project].as_str(), 13),
                    (&compact(u.input as f64), 7),
                    (
                        &compact(u.cache_read.saturating_add(u.cache_write) as f64),
                        7,
                    ),
                    (&compact(u.output as f64), 7),
                    (&compact(u.total() as f64), 7),
                ],
                if snapshot.now - event.ts < 20.0 {
                    80
                } else {
                    BASE
                },
            );
        }
    }
}

pub struct Display<'a> {
    pub width: u16,
    pub height: u16,
    pub mode: &'a str,
    pub status: &'a str,
    pub overlay: Option<(&'a str, &'a [String])>,
    pub providers: &'a [Status],
}

pub fn render(snapshot: &Snapshot, view: &View, display: Display<'_>) -> String {
    let height = display.height.clamp(1, 150);
    let width = display.width.clamp(1, 300);
    let mut canvas = Canvas::new(width, height, view.theme);
    if width < 50 || height < 12 {
        canvas.put(0, 0, "tokenUsage2 · enlarge the terminal", width, BRIGHT);
        return canvas.finish();
    }
    if let Some((title, lines)) = display.overlay {
        canvas.frame(Rect::new(0, 0, width, height), title);
        for (index, line) in lines.iter().take(usize::from(height - 3)).enumerate() {
            canvas.put(2, index as u16 + 1, line, width - 4, BASE);
        }
        canvas.put(2, height - 2, "Esc close · q quit", width - 4, DIM);
        return canvas.finish();
    }
    let clock = date_time(snapshot.now)
        .unwrap()
        .to_zoned_datetime(snapshot.tz.clone())
        .strftime("%a %d %b %H:%M:%S");
    let summary = format!(
        "◆ tokenUsage2 {}  {}    Today {}  ·  Week {}  ·  Month {}  ·  All {}    {}/min incl cache · {}/min fresh · 5m avg",
        env!("CARGO_PKG_VERSION"),
        display.mode,
        amount(&snapshot.totals.today, view.metric),
        amount(&snapshot.totals.week, view.metric),
        amount(&snapshot.totals.month, view.metric),
        amount(&snapshot.totals.all, view.metric),
        compact(snapshot.rate.total as f64 / 5.0),
        compact(snapshot.rate.fresh() as f64 / 5.0)
    );
    let clock = clock.to_string();
    let clock_width = clock.len() as u16;
    let show_clock = width > 125 && display.providers.is_empty();
    let badges = (display.providers.len() as u16 * 11).min(width / 3);
    for (index, status) in display.providers.iter().enumerate() {
        let marker = if status.health == Health::Unknown {
            '○'
        } else {
            '●'
        };
        let shade = match status.health {
            Health::Operational => 80,
            Health::Maintenance | Health::Degraded => 220,
            Health::Outage => 203,
            Health::Unknown => DIM,
        };
        let x = width - badges + index as u16 * 11;
        canvas.put(x, 0, &format!("{marker} {}", status.provider), 10, shade);
    }
    canvas.put(
        1,
        0,
        &summary,
        if show_clock {
            width - clock_width - 3
        } else {
            width - badges - 2
        },
        45,
    );
    if show_clock {
        canvas.put(width - clock_width - 1, 0, &clock, clock_width, DIM);
    }
    let account_height = (snapshot.accounts.len().min(100) as u16 + 3).min((height / 3).max(3));
    accounts(
        &mut canvas,
        Rect::new(0, 1, width, account_height),
        snapshot,
        view,
    );
    let y = account_height + 1;
    let available = height - y - 2;
    if available >= 8 {
        let tall = if available >= 15 {
            (available * 11 / 20).max(8)
        } else {
            available
        };
        let shades = timeline(&mut canvas, Rect::new(0, y, width, tall), snapshot, view);
        if available > tall {
            let split = if width >= 102 {
                width * 57 / 100
            } else {
                width
            };
            breakdown(
                &mut canvas,
                Rect::new(0, y + tall, split, available - tall),
                snapshot,
                view,
                &shades,
            );
            if split < width {
                activity(
                    &mut canvas,
                    Rect::new(split, y + tall, width - split, available - tall),
                    snapshot,
                    view,
                );
            }
        }
    }
    let detail = snapshot.alerts.first().map_or_else(
        || display.status.to_owned(),
        |(_, alert)| format!("{alert} · {}", display.status),
    );
    canvas.put(1, height - 2, &detail, width - 2, 80);
    let filtered = snapshot
        .accounts
        .first()
        .filter(|_| view.account.is_some())
        .map(|row| row.account.identity.as_deref().unwrap_or(""));
    let footer = filtered.map_or_else(|| "q quit   d/w/m period   ←/→ select   g group   b breakdown   v metric   a account   h heatmap   s sources   ? help".into(),
        |identity| format!("{}   ·   Esc overlays   a accounts   ? help", if view.redact { mask(identity) } else { identity.into() }));
    canvas.put(1, height - 1, &footer, width - 2, DIM);
    canvas.finish()
}
