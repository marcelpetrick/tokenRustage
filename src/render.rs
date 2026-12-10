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

type Column = (&'static str, u16, u8);

fn column_widths<const N: usize>(columns: &[Column; N], width: u16, flexible: usize) -> [u16; N] {
    let mut order: [usize; N] = std::array::from_fn(|index| index);
    order.sort_by_key(|&index| columns[index].2);
    let mut remaining = width - 2;
    let mut widths = [0; N];
    for index in order {
        let size = columns[index].1;
        if size < remaining {
            widths[index] = size;
            remaining -= size + 1;
        }
    }
    widths[flexible] += remaining;
    widths
}

fn columns<const N: usize>(
    canvas: &mut Canvas,
    x: u16,
    y: u16,
    widths: &[u16; N],
    cells: [(&str, u8); N],
) {
    let mut x = x + 2;
    for (&width, (text, shade)) in widths.iter().zip(cells) {
        if width != 0 {
            canvas.put(x, y, text, width, shade);
            x += width + 1;
        }
    }
}

fn fit_line<'a>(parts: impl IntoIterator<Item = &'a str>, separator: &str, width: u16) -> String {
    let mut line = String::new();
    for part in parts {
        let join = if line.is_empty() { "" } else { separator };
        if line.width() + join.width() + part.width() > usize::from(width) {
            break;
        }
        line.push_str(join);
        line.push_str(part);
    }
    line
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

fn price(cost: f64) -> String {
    if cost <= 0.0 {
        "$0".into()
    } else if cost < 0.01 {
        "<$0.01".into()
    } else if cost < 99.995 {
        format!("${cost:.2}")
    } else if cost < 999.5 {
        format!("${cost:.0}")
    } else {
        format!("${}", compact(cost))
    }
}

fn money(tally: &Tally) -> String {
    if tally.total > 0 && tally.unpriced >= tally.total {
        return "—".into();
    }
    let marker = if tally.unpriced != 0 { "≥" } else { "" };
    format!("{marker}{}", price(tally.cost))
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
    let percent = q.used_percent.clamp(0.0, 100.0);
    let slots = (percent / 12.5).round() as usize;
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
        } else if percent >= 85.0 {
            203
        } else if percent >= 60.0 {
            220
        } else {
            114
        },
    )
}

fn accounts(canvas: &mut Canvas, rect: Rect, snapshot: &Snapshot, view: &View) {
    canvas.frame(
        rect,
        &format!(
            "Accounts · {} found · {} running",
            snapshot.accounts.len(),
            snapshot
                .accounts
                .iter()
                .filter(|row| row.account.running > 0)
                .count()
        ),
    );
    let fields = [
        ("Account", 13, 0),
        ("Identity", 15, 7),
        ("Plan", 8, 8),
        ("Today", 7, 1),
        ("Week", 7, 2),
        ("Month", 7, 3),
        ("All", 7, 9),
        ("Last 24h", 24, 5),
        ("5h quota", 18, 4),
        ("Weekly quota", 19, 4),
        ("Idle", 6, 6),
        ("incl/m", 7, 6),
        ("fresh/m", 7, 6),
    ];
    let widths = column_widths(&fields, rect.width, 0);
    columns(
        canvas,
        rect.x,
        rect.y + 1,
        &widths,
        fields.map(|(title, _, _)| (title, DIM)),
    );
    let capacity = usize::from(rect.height.saturating_sub(3));
    let visible = if snapshot.accounts.len() > capacity {
        capacity.saturating_sub(1)
    } else {
        capacity
    };
    for (index, row) in snapshot.accounts.iter().take(visible).enumerate() {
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
        let peak = row.hourly.iter().max().copied().unwrap_or(0).max(1);
        let spark: String = row
            .hourly
            .iter()
            .map(|t| BARS[((8.0 * *t as f64 / peak as f64).ceil() as usize).min(8)])
            .collect();
        let idle = row
            .last
            .map_or_else(|| "—".into(), |ts| duration(snapshot.now - ts));
        let (short_quota, short_shade) = quota(row, "5h", snapshot.now);
        let (weekly_quota, weekly_shade) = quota(row, "week", snapshot.now);
        let shade = color(index, view.palette);
        columns(
            canvas,
            rect.x,
            rect.y + 2 + index as u16,
            &widths,
            [
                (&format!("{marker} {}", account.label), shade),
                (identity.as_deref().unwrap_or("—"), BASE),
                (account.plan.as_deref().unwrap_or("—"), DIM),
                (&amount(&row.totals.today, view.metric), BASE),
                (&amount(&row.totals.week, view.metric), BASE),
                (&amount(&row.totals.month, view.metric), BASE),
                (&amount(&row.totals.all, view.metric), DIM),
                (&spark, shade),
                (&short_quota, short_shade),
                (&weekly_quota, weekly_shade),
                (&idle, DIM),
                (&compact(row.rate.total as f64 / 5.0), BASE),
                (&compact(row.rate.fresh() as f64 / 5.0), BASE),
            ],
        );
    }
    if visible < snapshot.accounts.len() && capacity > visible {
        canvas.put(
            rect.x + 2,
            rect.y + 2 + visible as u16,
            &format!(
                "+{} more · press a to filter",
                snapshot.accounts.len() - visible
            ),
            rect.width - 4,
            DIM,
        );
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
    let body = rect.height - 5;
    let mut weights = BTreeMap::new();
    for bucket in &snapshot.buckets {
        for (name, tally) in &bucket.groups {
            *weights.entry(name.as_str()).or_insert(0.0) += tally.value(view.metric);
        }
    }
    let mut series: Vec<_> = weights.into_iter().collect();
    series.sort_by(|(a, x), (b, y)| y.total_cmp(x).then_with(|| a.cmp(b)));
    let mut shades: BTreeMap<_, _> = series
        .iter()
        .enumerate()
        .map(|(i, (key, _))| ((*key).to_owned(), color(i, view.palette)))
        .collect();
    if view.group == Group::Account {
        for (index, row) in snapshot.accounts.iter().enumerate() {
            let account = &row.account;
            let shade = color(index, view.palette);
            if let Some(entry) = shades.get_mut(&account.label) {
                *entry = shade;
            } else if let Some(entry) =
                shades.get_mut(&format!("{} [{}]", account.label, account.id))
            {
                *entry = shade;
            }
        }
    }
    let peak = snapshot
        .buckets
        .iter()
        .map(|bucket| bucket.total.value(view.metric))
        .fold(0.0, f64::max);
    let scale = if peak > 0.0 {
        8.0 * f64::from(body) / peak
    } else {
        0.0
    };
    let axis_amount = |value| {
        if view.metric == Metric::Cost {
            price(value)
        } else {
            compact(value)
        }
    };
    let left = rect.x + 10;
    let bottom = rect.y + body;
    for offset in 1..=body {
        canvas.put(left - 1, rect.y + offset, "│", 1, DIM);
    }
    for offset in [1, body / 2 + 1] {
        let value = peak * f64::from(body - offset + 1) / f64::from(body);
        canvas.put(rect.x + 2, rect.y + offset, &axis_amount(value), 7, DIM);
        canvas.put(left - 1, rect.y + offset, "┤", 1, DIM);
    }
    canvas.put(rect.x + 2, bottom + 1, "0", 7, DIM);
    canvas.put(left - 1, bottom + 1, "└", 1, DIM);
    let plot_width = usize::from(rect.width - 11);
    let count = snapshot.buckets.len().max(1);
    let step = (plot_width / count).max(1);
    let right = rect.x + rect.width - 1;
    let mut selected_label = None;
    for (index, bucket) in snapshot.buckets.iter().enumerate() {
        let start = (index * plot_width / count).max(index);
        let end = ((index + 1) * plot_width / count).max(index + 1);
        let x = left + start as u16;
        let bar_width = (end - start - 1).clamp(1, 7) as u16;
        if x >= right {
            break;
        }
        let mut top = 0.0;
        let mut cells = vec![(0.0, DIM, false); usize::from(body)];
        for &(name, _) in &series {
            let Some(tally) = bucket.groups.get(name) else {
                continue;
            };
            let value = tally.value(view.metric);
            let retained = if view.metric == Metric::Total {
                tally.usage.unsplit as f64
            } else {
                0.0
            };
            for (size, hatch) in [(value - retained, false), (retained, true)] {
                if size > 0.0 {
                    let end = (top + size * scale).min(f64::from(body) * 8.0);
                    let first = (top / 8.0).floor() as usize;
                    let last = (end / 8.0).ceil() as usize;
                    for (row, cell) in cells.iter_mut().enumerate().take(last).skip(first) {
                        let start = row as f64 * 8.0;
                        let overlap = end.min(start + 8.0) - top.max(start);
                        if overlap > cell.0 {
                            *cell = (overlap, shades[name], hatch);
                        }
                    }
                    top = end;
                }
            }
        }
        let rows = ((top / 8.0).ceil() as u16).min(body);
        for (row, (_, shade, hatch)) in (0..rows).zip(cells) {
            let start = f64::from(row) * 8.0;
            let level = (top - start).round().clamp(1.0, 8.0) as usize;
            let symbol = if hatch { '▒' } else { BARS[level] };
            canvas.put(
                x,
                bottom - row,
                &symbol.to_string().repeat(usize::from(bar_width)),
                bar_width,
                shade,
            );
        }
        if rows == 0
            && (bucket.total.usage.unsplit > 0
                || (view.metric == Metric::Cost && bucket.total.unpriced > 0))
        {
            canvas.put(x, bottom, "░", 1, DIM);
        }
        let date = match view.period {
            Period::Day => bucket.start.strftime("%d").to_string(),
            Period::Week => format!("W{:02}", bucket.start.iso_week_date().week()),
            Period::Month => bucket.start.strftime("%b").to_string(),
        };
        if snapshot.selected == index {
            selected_label = Some((x, date, rows));
        } else if (snapshot.buckets.len() - 1 - index)
            .is_multiple_of((date.len() + 1).div_ceil(step))
        {
            canvas.put(
                x,
                bottom + 1,
                &date,
                (right - x).min(date.len() as u16),
                DIM,
            );
        }
        if bucket.total.calls > 0 {
            let reuse = BARS[((bucket.cache_share * 8.0).ceil() as usize).min(8)];
            canvas.put(
                x,
                bottom + 2,
                &reuse.to_string().repeat(usize::from(bar_width)),
                bar_width,
                80,
            );
        }
    }
    if let Some((x, date, rows)) = selected_label {
        canvas.put(
            x,
            bottom + 1,
            &date,
            (right - x).min(date.len() as u16),
            220,
        );
        let selected = &snapshot.buckets[snapshot.selected].total;
        if selected.value(view.metric) > 0.0
            || (view.metric == Metric::Cost && selected.unpriced > 0)
        {
            let value = amount(selected, view.metric);
            let x = x.min(right - value.width() as u16);
            canvas.put(
                x,
                bottom - rows.min(body - 1),
                &value,
                value.width() as u16,
                220,
            );
        }
    }
    canvas.put(rect.x + 2, bottom + 2, "cache%", 7, DIM);
    let mut x = rect.x + 2;
    let retained = snapshot
        .buckets
        .iter()
        .any(|bucket| bucket.total.usage.unsplit > 0);
    let unpriced = view.metric == Metric::Cost
        && snapshot
            .buckets
            .iter()
            .any(|bucket| bucket.total.unpriced > 0);
    let legend = series
        .into_iter()
        .filter(|(_, value)| *value > 0.0)
        .map(|(name, _)| (format!("■ {name}"), shades[name]))
        .chain(
            retained.then_some((
                if view.metric == Metric::Total {
                    "▒ retained daily total (split unknown)"
                } else {
                    "░ retained daily total (total view only)"
                }
                .into(),
                DIM,
            )),
        )
        .chain(unpriced.then_some(("░ unpriced usage".into(), DIM)));
    for (label, shade) in legend {
        let width = label.width().min(usize::from(right.saturating_sub(x))) as u16;
        canvas.put(x, bottom + 3, &label, width, shade);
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
    let fields = [
        (view.detail.name(), 12, 0),
        ("Route / Time", 13, 6),
        ("Calls", 5, 3),
        ("Input", 6, 4),
        ("Cache R", 7, 2),
        ("Cache W", 7, 5),
        ("Output", 6, 1),
        ("Total", 7, 0),
        ("Cost", 7, 2),
        ("Share", 13, 2),
    ];
    let widths = column_widths(&fields, rect.width, 0);
    columns(
        canvas,
        rect.x,
        rect.y + 1,
        &widths,
        fields.map(|(title, _, _)| (title, DIM)),
    );
    if snapshot.breakdown.is_empty() {
        canvas.put(
            rect.x + 2,
            rect.y + 2,
            "no usage in this bucket",
            rect.width - 4,
            DIM,
        );
        return;
    }
    let whole = selected.total.value(view.metric);
    let summary = format!("Σ {} rows", snapshot.breakdown.len());
    let rows = snapshot
        .breakdown
        .iter()
        .take(usize::from(rect.height - 4))
        .enumerate()
        .map(|(index, row)| {
            let shade = if view.group == view.detail {
                shades.get(&row.name).copied().unwrap_or(BASE)
            } else if view.detail == Group::Model && view.group == Group::Backend {
                shades.get(&row.extra).copied().unwrap_or(BASE)
            } else {
                BASE
            };
            (
                rect.y + 2 + index as u16,
                row.name.as_str(),
                row.extra.as_str(),
                &row.tally,
                Some(if whole == 0.0 {
                    0.0
                } else {
                    row.tally.value(view.metric) / whole
                }),
                shade,
            )
        });
    for (y, name, extra, tally, share, shade) in rows.chain(std::iter::once((
        rect.y + rect.height - 2,
        summary.as_str(),
        "",
        &selected.total,
        None,
        BRIGHT,
    ))) {
        let u = tally.usage;
        let share = share.map_or_else(String::new, |share| {
            let filled = (share.clamp(0.0, 1.0) * 8.0).round() as usize;
            format!(
                "{}{} {:.0}%",
                "█".repeat(filled),
                "░".repeat(8 - filled),
                share * 100.0
            )
        });
        columns(
            canvas,
            rect.x,
            y,
            &widths,
            [
                (name, shade),
                (extra, DIM),
                (&compact(tally.calls as f64), DIM),
                (&compact(u.input as f64), shade),
                (&compact(u.cache_read as f64), shade),
                (&compact(u.cache_write as f64), shade),
                (&compact(u.output as f64), shade),
                (&compact(tally.total as f64), 220),
                (&money(tally), shade),
                (&share, shade),
            ],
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
            let y = rect.y + 2 + day as u16;
            canvas.put(
                rect.x + 2,
                y,
                ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][day],
                3,
                80,
            );
            canvas.put(rect.x + 6, y, &values, rect.width - 7, 80);
        }
    } else {
        canvas.frame(rect, "Live feed · newest first");
        let fields = [
            ("Time", 8, 0),
            ("Account", 11, 1),
            ("Model", 14, 2),
            ("Project", 12, 5),
            ("Input", 6, 4),
            ("Cache", 6, 3),
            ("Output", 6, 3),
            ("Total", 7, 0),
        ];
        let widths = column_widths(&fields, rect.width, 2);
        columns(
            canvas,
            rect.x,
            rect.y + 1,
            &widths,
            fields.map(|(title, _, _)| (title, DIM)),
        );
        if snapshot.recent.is_empty() {
            canvas.put(
                rect.x + 2,
                rect.y + 2,
                "waiting for the first request…",
                rect.width - 4,
                DIM,
            );
        }
        let accounts: BTreeMap<_, _> = snapshot
            .accounts
            .iter()
            .enumerate()
            .map(|(index, row)| {
                (
                    row.account.id.as_str(),
                    (row.account.label.as_str(), color(index, view.palette)),
                )
            })
            .collect();
        for (i, event) in snapshot
            .recent
            .iter()
            .take(usize::from(rect.height - 3))
            .enumerate()
        {
            let age = snapshot.now - event.ts;
            let moment = date_time(event.ts)
                .unwrap()
                .to_zoned_datetime(snapshot.tz.clone());
            let stamp = moment
                .strftime(if age < 86_400.0 { "%H:%M:%S" } else { "%d %b" })
                .to_string();
            let (label, shade) = accounts
                .get(event.account.as_str())
                .copied()
                .unwrap_or((&event.account, DIM));
            let u = event.usage;
            columns(
                canvas,
                rect.x,
                rect.y + 2 + i as u16,
                &widths,
                [
                    (&stamp, if age < 20.0 { 80 } else { DIM }),
                    (label, shade),
                    (&event.model, BASE),
                    (snapshot.recent_projects[&event.project].as_str(), DIM),
                    (&compact(u.input as f64), BASE),
                    (
                        &compact(u.cache_read.saturating_add(u.cache_write) as f64),
                        DIM,
                    ),
                    (&compact(u.output as f64), BASE),
                    (&compact(u.total() as f64), 220),
                ],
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
    let summary_width = if show_clock {
        width - clock_width - 3
    } else {
        width - badges - 2
    };
    let summary = [
        format!(
            "◆ tokenUsage2 {}  {}",
            env!("CARGO_PKG_VERSION"),
            display.mode
        ),
        format!("Today {}", amount(&snapshot.totals.today, view.metric)),
        format!("Week {}", amount(&snapshot.totals.week, view.metric)),
        format!("Month {}", amount(&snapshot.totals.month, view.metric)),
        format!("All {}", amount(&snapshot.totals.all, view.metric)),
        format!(
            "{}/min incl cache · {}/min fresh · 5m avg",
            compact(snapshot.rate.total as f64 / 5.0),
            compact(snapshot.rate.fresh() as f64 / 5.0)
        ),
    ];
    let summary = fit_line(summary.iter().map(String::as_str), " · ", summary_width);
    canvas.put(1, 0, &summary, summary_width, 45);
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
            let split = if width >= 120 {
                width * 55 / 100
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
    let footer = filtered.map_or_else(
        || {
            fit_line(
                [
                    "q quit",
                    "? help",
                    "d/w/m period",
                    "←/→ select",
                    "g group",
                    "b breakdown",
                    "v metric",
                    "a account",
                    "h heatmap",
                    "s sources",
                ],
                "   ",
                width - 2,
            )
        },
        |identity| {
            let identity = if view.redact {
                mask(identity)
            } else {
                identity.into()
            };
            fit_line(
                ["Esc overlays", "a accounts", "? help", &identity],
                "   ",
                width - 2,
            )
        },
    );
    canvas.put(1, height - 1, &footer, width - 2, DIM);
    canvas.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{demo, discovery::Alerts, pricing::Pricing};
    use jiff::tz::TimeZone;

    #[test]
    fn canvas_ignores_outside_text_and_frames_without_room_for_borders() {
        let mut canvas = Canvas::new(8, 3, Theme::Plain);
        canvas.put(7, 0, "edit", 0, BRIGHT);
        canvas.put(8, 1, "edit", 4, BRIGHT);
        canvas.put(0, 3, "edit", 4, BRIGHT);
        canvas.frame(Rect::new(0, 0, 3, 3), "narrow");
        canvas.frame(Rect::new(0, 0, 8, 1), "short");
        canvas.put(7, 2, "edit", 4, BRIGHT);
        assert_eq!(canvas.finish(), "        \n        \n       e\n");
    }

    #[test]
    fn account_panel_with_only_a_header_keeps_the_bottom_border() {
        let now = 1_774_785_600.0;
        let view = View {
            theme: Theme::Plain,
            ..View::default()
        };
        let snapshot = demo::dataset(now).snapshot(
            &view,
            now,
            &TimeZone::UTC,
            Some(14),
            &Pricing::default(),
            &Alerts::default(),
        );
        let mut canvas = Canvas::new(80, 3, view.theme);
        accounts(&mut canvas, Rect::new(0, 0, 80, 3), &snapshot, &view);
        let frame = canvas.finish();
        assert!(frame.contains("Accounts · 4 found"));
        assert!(frame.lines().last().unwrap().starts_with("╰─"));
        assert!(!frame.contains("more ·"));
    }

    #[test]
    fn timeline_orders_equal_usage_by_series_label() {
        let now = 1_774_785_600.0;
        let view = View {
            theme: Theme::Plain,
            ..View::default()
        };
        let mut snapshot = demo::dataset(now).snapshot(
            &view,
            now,
            &TimeZone::UTC,
            Some(14),
            &Pricing::default(),
            &Alerts::default(),
        );
        for bucket in &mut snapshot.buckets {
            let tally = bucket.total.clone();
            bucket.groups = [("alpha".into(), tally.clone()), ("beta".into(), tally)].into();
        }
        let mut canvas = Canvas::new(100, 12, view.theme);
        let shades = timeline(&mut canvas, Rect::new(0, 0, 100, 12), &snapshot, &view);
        assert_eq!(shades.get("alpha"), Some(&COLORS[0]));
        assert_eq!(shades.get("beta"), Some(&COLORS[1]));
        let frame = canvas.finish();
        assert!(frame.contains("Timeline · day · account"));
        assert!(frame.contains("■ alpha"));
        assert!(frame.contains("■ beta"));
    }
}
