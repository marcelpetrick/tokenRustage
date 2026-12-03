// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute, terminal,
};
use jiff::tz::TimeZone;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use crate::app::{Runtime, now};
use crate::archive::private_directory;
use crate::records::date_time;
use crate::render::{Display, render};
use crate::snapshot::{Group, Metric, Period, Snapshot, Theme, View};

const INTERVALS: [f64; 6] = [0.5, 1.0, 2.0, 5.0, 10.0, 30.0];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Help,
    Sources,
    About,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    None,
    Quit,
    Refresh,
    Persist,
    Reset,
    Export,
}

pub struct Controller {
    pub view: View,
    factory: View,
    pub paused: bool,
    overlay: Option<Overlay>,
}

impl Controller {
    pub fn new(view: View, factory: View) -> Self {
        Self {
            view,
            factory,
            paused: false,
            overlay: None,
        }
    }

    pub fn handle(&mut self, key: KeyEvent, accounts: &[String], page: usize) -> Action {
        if key.kind == KeyEventKind::Release {
            return Action::None;
        }
        let view = &mut self.view;
        match key.code {
            KeyCode::Char('q' | 'Q') => return Action::Quit,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Action::Quit;
            }
            KeyCode::Char('r') => return Action::Refresh,
            KeyCode::Char('R') => {
                self.view = self.factory.clone();
                self.overlay = None;
                self.paused = false;
                return Action::Reset;
            }
            KeyCode::Char('e') => return Action::Export,
            KeyCode::Esc => {
                self.overlay = None;
                return Action::None;
            }
            KeyCode::Char('?') | KeyCode::F(1) => {
                self.toggle(Overlay::Help);
                return Action::None;
            }
            KeyCode::Char('s') => {
                self.toggle(Overlay::Sources);
                return Action::None;
            }
            KeyCode::Char('i') => {
                self.toggle(Overlay::About);
                return Action::None;
            }
            KeyCode::Char(' ') => {
                self.paused = !self.paused;
                return Action::None;
            }
            KeyCode::Left | KeyCode::Char('[' | ',') => {
                view.cursor = view.cursor.saturating_add(1);
                return Action::None;
            }
            KeyCode::Right | KeyCode::Char(']' | '.') => {
                view.cursor = view.cursor.saturating_sub(1);
                return Action::None;
            }
            KeyCode::PageUp => {
                view.cursor = view.cursor.saturating_add(page);
                return Action::None;
            }
            KeyCode::PageDown => {
                view.cursor = view.cursor.saturating_sub(page);
                return Action::None;
            }
            KeyCode::Home => {
                view.cursor = usize::MAX;
                return Action::None;
            }
            KeyCode::End => {
                view.cursor = 0;
                return Action::None;
            }
            KeyCode::Char('d' | '1') => set_period(view, Period::Day),
            KeyCode::Char('w' | '2') => set_period(view, Period::Week),
            KeyCode::Char('m' | '3') => set_period(view, Period::Month),
            KeyCode::Char('g') => {
                view.group = cycle(
                    &[
                        Group::Account,
                        Group::Tool,
                        Group::Backend,
                        Group::Model,
                        Group::Project,
                    ],
                    view.group,
                )
            }
            KeyCode::Char('b') => {
                view.detail = cycle(
                    &[
                        Group::Model,
                        Group::Project,
                        Group::Session,
                        Group::Backend,
                        Group::Account,
                        Group::Tool,
                    ],
                    view.detail,
                )
            }
            KeyCode::Char('v') => {
                view.metric = cycle(
                    &[Metric::Total, Metric::Fresh, Metric::Output, Metric::Cost],
                    view.metric,
                )
            }
            KeyCode::Char('t') => {
                view.theme = cycle(
                    &[Theme::Default, Theme::Midnight, Theme::Amber, Theme::Plain],
                    view.theme,
                )
            }
            KeyCode::Char('a') => {
                let position = view
                    .account
                    .as_ref()
                    .and_then(|id| accounts.iter().position(|a| a == id));
                view.account = accounts.get(position.map_or(0, |i| i + 1)).cloned();
            }
            KeyCode::Char('h') => view.heatmap = !view.heatmap,
            KeyCode::Char('x') => view.redact = !view.redact,
            KeyCode::Char('p') => view.palette = (view.palette + 1) % (1 << 32),
            KeyCode::Char('+' | '=') => {
                view.interval = INTERVALS
                    .into_iter()
                    .find(|value| *value > view.interval)
                    .unwrap_or(30.0)
            }
            KeyCode::Char('-' | '_') => {
                view.interval = INTERVALS
                    .into_iter()
                    .rev()
                    .find(|value| *value < view.interval)
                    .unwrap_or(0.5)
            }
            _ => return Action::None,
        }
        Action::Persist
    }

    fn toggle(&mut self, overlay: Overlay) {
        self.overlay = (self.overlay != Some(overlay)).then_some(overlay);
    }

    fn overlay(&self, runtime: &Runtime) -> Option<(&'static str, Vec<String>)> {
        match self.overlay? {
            Overlay::Help => Some((
                "Keyboard help",
                [
                    "d/w/m or 1/2/3   Daily, weekly and monthly buckets",
                    "←/→ or [/]       Select a bucket",
                    "PgUp/PgDn        Move one page",
                    "Home/End         Oldest / latest bucket",
                    "g / b / v        Group, breakdown, metric",
                    "a                Cycle accounts",
                    "h                Heatmap / live feed",
                    "e                Export timeline and breakdown as CSV",
                    "p / t / x        Shuffle palette, theme, redact identity",
                    "r / Space       Rescan, pause/resume refresh",
                    "+ / -            Increase/decrease refresh interval",
                    "Shift+R          Restore factory view and remove saved preferences",
                    "s / i / ?        Sources, about, help",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            )),
            Overlay::Sources => Some(("Sources", runtime.doctor(&self.view))),
            Overlay::About => Some((
                "About",
                vec![
                    format!("tokenUsage2 {} · Rust rewrite", env!("CARGO_PKG_VERSION")),
                    "Marcel Petrick · mail@marcelpetrick.it".into(),
                    "GPL-3.0-or-later · SQLite, Ratatui and Crossterm".into(),
                    "https://github.com/marcelpetrick/tokenRustage".into(),
                ],
            )),
        }
    }
}

fn set_period(view: &mut View, period: Period) {
    if view.period != period {
        view.period = period;
        view.cursor = 0;
    }
}

fn cycle<T: Copy + PartialEq>(choices: &[T], value: T) -> T {
    choices[choices
        .iter()
        .position(|item| *item == value)
        .map_or(0, |i| (i + 1) % choices.len())]
}

fn pref<T: DeserializeOwned>(data: &Value, key: &str) -> Option<T> {
    serde_json::from_value(data[key].clone()).ok()
}

pub fn load_preferences(path: &Path) -> View {
    let raw = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_default();
    let default = View::default();
    View {
        period: pref(&raw, "period").unwrap_or(default.period),
        group: pref(&raw, "group").unwrap_or(default.group),
        detail: pref(&raw, "detail").unwrap_or(default.detail),
        metric: pref(&raw, "metric").unwrap_or(default.metric),
        theme: pref(&raw, "theme").unwrap_or(default.theme),
        palette: pref::<u32>(&raw, "palette")
            .map(u64::from)
            .unwrap_or(default.palette),
        redact: pref(&raw, "redact").unwrap_or(default.redact),
        heatmap: pref(&raw, "heatmap").unwrap_or(default.heatmap),
        interval: pref::<f64>(&raw, "interval")
            .filter(|n| INTERVALS.contains(n))
            .unwrap_or(default.interval),
        account: pref::<String>(&raw, "account").filter(|id| !id.is_empty()),
        cursor: 0,
    }
}

pub fn save_preferences(path: &Path, view: &View) -> Result<()> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    private_directory(directory)?;
    let mut scratch = NamedTempFile::new_in(directory)?;
    let mut data = serde_json::to_value(view)?;
    data["version"] = json!(1);
    serde_json::to_writer_pretty(&mut scratch, &data)?;
    writeln!(scratch)?;
    scratch.as_file().sync_all()?;
    scratch.persist(path)?;
    Ok(())
}

pub fn reset_preferences(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn export(snapshot: &Snapshot, view: &View, directory: &Path) -> Result<(PathBuf, PathBuf)> {
    private_directory(directory)?;
    let ts = date_time(snapshot.now)
        .unwrap()
        .to_zoned_datetime(snapshot.tz.clone())
        .strftime("%Y%m%d-%H%M%S");
    let mut timeline = NamedTempFile::new_in(directory)?;
    let mut detail = NamedTempFile::new_in(directory)?;
    snapshot.write_csv(view, &mut timeline, false)?;
    snapshot.write_csv(view, &mut detail, true)?;
    for attempt in 1_u64.. {
        let suffix = if attempt == 1 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let a = directory.join(format!("timeline-{ts}{suffix}.csv"));
        let b = directory.join(format!("breakdown-{ts}{suffix}.csv"));
        if a.exists() || b.exists() {
            continue;
        }
        match timeline.persist_noclobber(&a) {
            Ok(_) => {}
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                timeline = error.file;
                continue;
            }
            Err(error) => return Err(error.into()),
        }
        if let Err(error) = detail.persist_noclobber(&b) {
            fs::remove_file(&a)?;
            return Err(error.into());
        }
        return Ok((a, b));
    }
    unreachable!()
}

struct Screen;

impl Screen {
    fn open(stdout: &mut impl Write) -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let screen = Self;
        execute!(stdout, terminal::EnterAlternateScreen, Hide)?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), Show, terminal::LeaveAlternateScreen);
    }
}

pub fn width_for_buckets(width: u16) -> usize {
    usize::from(width.min(300).saturating_sub(12)) / 3
}

pub fn run(mut runtime: Runtime, view: View, factory: View, tz: TimeZone) -> Result<()> {
    let signal = Arc::new(AtomicBool::new(false));
    let interrupted = Arc::clone(&signal);
    ctrlc::set_handler(move || interrupted.store(true, Ordering::Relaxed))?;
    let mut controller = Controller::new(view, factory);
    let mut stdout = io::stdout();
    let _screen = Screen::open(&mut stdout)?;
    let filename = runtime.paths.state.join("tokenusage2/view.json");
    let exports = runtime.paths.data.join("tokenusage2/exports");
    let mut instant = Instant::now();
    let mut notice = String::new();
    let mut seen_alerts = BTreeSet::new();
    let mut redraw = true;
    let mut snapshot = None;
    while !signal.load(Ordering::Relaxed) {
        let due = instant.elapsed().as_secs_f64() >= controller.view.interval;
        if due && !controller.paused {
            notice = runtime
                .refresh(now())
                .err()
                .map_or_else(String::new, |err| format!("Refresh: {err}"));
            instant = Instant::now();
            redraw = true;
        }
        if redraw || snapshot.is_none() {
            runtime.providers.poll();
            let (width, height) = terminal::size()?;
            let time = now();
            let view = &mut controller.view;
            let data = runtime.data.snapshot(
                view,
                time,
                &tz,
                Some(width_for_buckets(width)),
                &runtime.pricing,
                &runtime.config.alerts,
            );
            view.cursor = view.cursor.min(data.span.saturating_sub(1));
            let beat = format!(
                "{} usage records · {} files read · {}",
                runtime.data.events.len(),
                runtime.report.files_read,
                if controller.paused {
                    "paused".into()
                } else {
                    format!("refresh every {}s", view.interval)
                }
            );
            let status = if notice.is_empty() {
                beat
            } else {
                format!("{notice} · {beat}")
            };
            for (key, message) in &data.alerts {
                if seen_alerts.insert(key.clone()) {
                    if runtime.config.alerts.bell {
                        write!(stdout, "\x07")?;
                    }
                    if runtime.config.alerts.notify {
                        let message = crate::render::clean(message);
                        std::thread::spawn(move || {
                            let _ = std::process::Command::new("notify-send")
                                .args(["--app-name=tokenUsage2", "tokenUsage2", &message])
                                .status();
                        });
                    }
                }
            }
            let overlay = controller.overlay(&runtime);
            let overlay = overlay
                .as_ref()
                .map(|(title, lines)| (*title, lines.as_slice()));
            let frame = render(
                &data,
                &controller.view,
                Display {
                    width,
                    height,
                    mode: runtime.mode(),
                    status: &status,
                    overlay,
                    providers: runtime.providers.statuses(),
                },
            );
            execute!(stdout, MoveTo(0, 0))?;
            write!(
                stdout,
                "{}",
                frame.trim_end_matches('\n').replace('\n', "\r\n")
            )?;
            stdout.flush()?;
            snapshot = Some(data);
            redraw = false;
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        match event::read()? {
            Event::Resize(_, _) => redraw = true,
            Event::Key(key) => {
                let rows = runtime
                    .data
                    .accounts
                    .iter()
                    .map(|a| a.id.clone())
                    .collect::<Vec<_>>();
                let previous = snapshot.as_ref().unwrap();
                let action = controller.handle(key, &rows, previous.buckets.len());
                match action {
                    Action::Quit => break,
                    Action::Refresh => {
                        notice = runtime
                            .refresh(now())
                            .err()
                            .map_or_else(|| "Rescanned".into(), |err| format!("Refresh: {err}"));
                        instant = Instant::now();
                    }
                    Action::Persist => {
                        if let Err(error) = save_preferences(&filename, &controller.view) {
                            notice = format!("Preferences: {error}");
                        }
                    }
                    Action::Reset => {
                        notice = reset_preferences(&filename).err().map_or_else(
                            || "Factory view restored".into(),
                            |err| format!("Preferences: {err}"),
                        );
                    }
                    Action::Export => {
                        notice = match export(previous, &controller.view, &exports) {
                            Ok((a, b)) => format!(
                                "CSV exported · {} · {}",
                                a.file_name().unwrap().to_string_lossy(),
                                b.file_name().unwrap().to_string_lossy()
                            ),
                            Err(error) => format!("Export: {error}"),
                        };
                    }
                    Action::None => {}
                }
                redraw = true;
            }
            _ => {}
        }
    }
    Ok(())
}
