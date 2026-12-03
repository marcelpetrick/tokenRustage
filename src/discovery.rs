// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use crate::backend::{Hint, endpoint_label, launchers};
use crate::records::{Tool, text};

pub type Env = BTreeMap<String, String>;

const RC_FILES: &[&str] = &[
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".bashrc",
    ".bash_profile",
    ".profile",
    ".config/fish/config.fish",
];
const VARIABLES: [(Tool, &str); 2] = [
    (Tool::Claude, "CLAUDE_CONFIG_DIR"),
    (Tool::Codex, "CODEX_HOME"),
];
pub(crate) static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?").unwrap());
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|[\s;({])([A-Za-z_][A-Za-z0-9_]*)=(?:"([^"]*)"|'([^']*)'|([^\s;'"()]+))"#)
        .unwrap()
});
static FISH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*set\s+(?:-[A-Za-z]+\s+)*([A-Za-z_][A-Za-z0-9_]*)\s+(\S+)").unwrap()
});

#[derive(Clone, Debug)]
pub struct Account {
    pub id: String,
    pub tool: Tool,
    pub home: PathBuf,
    pub label: String,
    pub identity: Option<String>,
    pub plan: Option<String>,
    pub origin: String,
    pub running: u32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub discovery: DiscoverySettings,
    pub labels: BTreeMap<String, String>,
    pub backends: toml::map::Map<String, toml::Value>,
    pub prices: toml::map::Map<String, toml::Value>,
    pub alerts: Alerts,
    pub provider_status: StatusSettings,
}

#[derive(Deserialize)]
#[serde(default)]
pub struct DiscoverySettings {
    pub claude_homes: Vec<String>,
    pub codex_homes: Vec<String>,
    pub opencode_dbs: Vec<String>,
    pub ignore: Vec<String>,
    pub scan_home: bool,
    pub rc_files: Option<Vec<String>>,
}

impl Default for DiscoverySettings {
    fn default() -> Self {
        Self {
            claude_homes: vec![],
            codex_homes: vec![],
            opencode_dbs: vec![],
            ignore: vec![],
            scan_home: true,
            rc_files: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alerts {
    pub quota_percent: f64,
    pub burn_factor: f64,
    pub burn_floor: f64,
    pub notify: bool,
    pub bell: bool,
}

impl Default for Alerts {
    fn default() -> Self {
        Self {
            quota_percent: 90.0,
            burn_factor: 5.0,
            burn_floor: 250_000.0,
            notify: false,
            bell: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatusSettings {
    pub enabled: bool,
    pub refresh_seconds: f64,
    pub timeout_seconds: f64,
}

impl Default for StatusSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            refresh_seconds: 300.0,
            timeout_seconds: 2.0,
        }
    }
}

pub struct Paths {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    pub fn new(home: PathBuf, env: &Env) -> Self {
        let xdg = |name, fallback| {
            env.get(name)
                .filter(|dir| !dir.is_empty())
                .map_or_else(|| home.join(fallback), PathBuf::from)
        };
        Self {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            state: xdg("XDG_STATE_HOME", ".local/state"),
            home,
        }
    }
}

pub fn load_config(explicit: Option<&Path>, paths: &Paths) -> Result<Config> {
    let default = paths.config.join("tokenusage2/config.toml");
    let path = explicit.unwrap_or(&default);
    let data = match fs::read_to_string(path) {
        Ok(data) => data,
        Err(error) if explicit.is_none() && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Config::default());
        }
        Err(error) => return Err(error).with_context(|| format!("config {}", path.display())),
    };
    let config: Config =
        toml::from_str(&data).with_context(|| format!("config {}", path.display()))?;
    if !(0.0..=100.0).contains(&config.alerts.quota_percent)
        || [config.alerts.burn_factor, config.alerts.burn_floor]
            .iter()
            .any(|n| !n.is_finite() || *n < 0.0)
    {
        bail!("invalid [alerts] thresholds");
    }
    if !(30.0..=3600.0).contains(&config.provider_status.refresh_seconds)
        || !(0.1..=10.0).contains(&config.provider_status.timeout_seconds)
    {
        bail!("invalid [provider_status] timing");
    }
    if config.backends.values().any(|label| !label.is_str()) {
        bail!("[backends] must map strings to strings");
    }
    Ok(config)
}

pub fn display_path(path: &Path, home: &Path) -> String {
    path.strip_prefix(home).map_or_else(
        |_| path.display().to_string(),
        |path| format!("~/{}", path.display()),
    )
}

pub fn expand(raw: &str, home: &Path, env: &Env) -> PathBuf {
    let value = raw.trim();
    let value = if value == "~" || value.starts_with("~/") {
        format!("{}{}", home.display(), &value[1..])
    } else {
        value.to_owned()
    };
    let home = home.to_string_lossy();
    PathBuf::from(
        REFERENCE
            .replace_all(&value, |cap: &regex::Captures| {
                if &cap[1] == "HOME" {
                    home.to_string()
                } else {
                    env.get(&cap[1])
                        .cloned()
                        .unwrap_or_else(|| cap[0].to_owned())
                }
            })
            .into_owned(),
    )
}

fn json_file(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn identity(tool: Tool, path: &Path, home: &Path) -> (Option<String>, Option<String>) {
    match tool {
        Tool::Claude => {
            let mut candidates = vec![path.join(".claude.json")];
            if path == home.join(".claude") {
                candidates.insert(0, home.join(".claude.json"));
            }
            for path in candidates {
                let data = json_file(&path);
                let account = &data["oauthAccount"];
                if let Some(email) = account["emailAddress"].as_str().filter(|x| !x.is_empty()) {
                    let tier = ["userRateLimitTier", "organizationType", "billingType"]
                        .into_iter()
                        .find_map(|key| account[key].as_str().filter(|name| !name.is_empty()));
                    let plan = tier.map(|name| {
                        ["default_claude_", "claude_", "default_"]
                            .iter()
                            .find_map(|prefix| name.strip_prefix(prefix))
                            .unwrap_or(name)
                            .replace('_', " ")
                    });
                    return (Some(email.into()), plan);
                }
                if !text(&data["primaryApiKey"], "").is_empty() {
                    return (Some("API key".into()), None);
                }
            }
        }
        Tool::Codex => {
            let data = json_file(&path.join("auth.json"));
            let claims = data["tokens"]["id_token"]
                .as_str()
                .and_then(|token| token.split('.').nth(1))
                .and_then(|payload| URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok())
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .unwrap_or_default();
            if let Some(email) = claims["email"].as_str().filter(|x| !x.is_empty()) {
                return (
                    Some(email.into()),
                    claims["https://api.openai.com/auth"]["chatgpt_plan_type"]
                        .as_str()
                        .map(str::to_owned),
                );
            }
            if !text(&data["OPENAI_API_KEY"], "").is_empty()
                || text(&data["auth_mode"], "").starts_with("api")
            {
                return (Some("API key".into()), None);
            }
        }
        Tool::Opencode => {}
    }
    (None, None)
}

pub(crate) fn assignments(line: &str) -> impl Iterator<Item = (&str, &str)> {
    ASSIGN
        .captures_iter(line)
        .chain(FISH.captures_iter(line))
        .filter_map(|cap| {
            let name = cap.get(1)?.as_str();
            let value = (2..=4)
                .find_map(|n| cap.get(n))?
                .as_str()
                .trim_matches(['"', '\'']);
            (!value.is_empty()).then_some((name, value))
        })
}

fn rc_candidates(
    paths: &Paths,
    config: &Config,
    env: &Env,
    hints: &mut Vec<Hint>,
) -> Vec<(Tool, PathBuf, String)> {
    let rc_files = config.discovery.rc_files.as_ref().map_or_else(
        || {
            RC_FILES
                .iter()
                .map(|name| paths.home.join(name))
                .collect::<Vec<_>>()
        },
        |files| {
            files
                .iter()
                .map(|raw| expand(raw, &paths.home, env))
                .collect()
        },
    );
    let mut result = Vec::new();
    for file in rc_files {
        let Ok(body) = fs::read_to_string(&file) else {
            continue;
        };
        let name = file
            .file_name()
            .and_then(|part| part.to_str())
            .unwrap_or("shell rc");
        hints.extend(launchers(&body, name));
        for line in body
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
        {
            for (key, value) in assignments(line) {
                if let Some((tool, _)) = VARIABLES.iter().find(|(_, variable)| *variable == key) {
                    result.push((*tool, expand(value, &paths.home, env), format!("rc:{name}")));
                }
            }
        }
    }
    result
}

fn session_tool(comm: &str, argv: &[&str]) -> Option<Tool> {
    let (tool, skip) = match comm {
        "claude" => (Tool::Claude, 1),
        "codex" => (Tool::Codex, 1),
        "opencode" => (Tool::Opencode, 1),
        "node" | "bun"
            if argv
                .iter()
                .skip(1)
                .take(2)
                .any(|arg| arg.contains("@anthropic-ai/claude-code")) =>
        {
            (Tool::Claude, 2)
        }
        _ => return None,
    };
    const VALUE_FLAGS: &[&str] = &[
        "-c",
        "--config",
        "-m",
        "--model",
        "-p",
        "--profile",
        "-C",
        "--cd",
        "-s",
        "--sandbox",
        "-a",
        "--ask-for-approval",
        "-i",
        "--image",
        "--add-dir",
        "--settings",
        "--permission-mode",
        "--mcp-config",
        "--fallback-model",
        "--session-id",
        "-r",
        "--resume",
    ];
    let mut tail = argv.iter().skip(skip);
    let mut subcommand = "";
    while let Some(arg) = tail.next() {
        if VALUE_FLAGS.contains(arg) {
            tail.next();
        } else if !arg.starts_with('-') {
            subcommand = arg;
            break;
        }
    }
    let helpers: &[&str] = match tool {
        Tool::Claude => &[
            "mcp",
            "config",
            "doctor",
            "update",
            "install",
            "migrate-installer",
            "setup-token",
            "plugin",
        ],
        Tool::Codex => &[
            "app-server",
            "mcp-server",
            "mcp",
            "login",
            "logout",
            "completion",
            "debug",
            "sandbox",
            "apply",
            "proto",
        ],
        Tool::Opencode => &[],
    };
    (!helpers.contains(&subcommand)).then_some(tool)
}

fn processes(
    root: &Path,
    paths: &Paths,
    env: &Env,
    hints: &mut Vec<Hint>,
    opencode: &mut u32,
) -> Vec<(Tool, PathBuf, String)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_string_lossy();
        if pid.parse::<u32>().is_err() {
            continue;
        }
        let dir = entry.path();
        let Ok(command) = fs::read_to_string(dir.join("comm")) else {
            continue;
        };
        let command = command.trim();
        if !["claude", "codex", "opencode", "node", "bun"].contains(&command) {
            continue;
        }
        let raw_args = fs::read(dir.join("cmdline")).unwrap_or_default();
        let argv: Vec<_> = raw_args
            .split(|b| *b == 0)
            .filter(|part| !part.is_empty())
            .filter_map(|part| std::str::from_utf8(part).ok())
            .collect();
        let Some(tool) = session_tool(command, &argv) else {
            continue;
        };
        let Some((_, variable)) = VARIABLES.iter().find(|(candidate, _)| *candidate == tool) else {
            *opencode += 1;
            continue;
        };
        let raw = fs::read(dir.join("environ")).unwrap_or_default();
        let value = |key: &str| {
            let prefix = format!("{key}=");
            raw.split(|byte| *byte == 0)
                .filter_map(|pair| pair.strip_prefix(prefix.as_bytes()))
                .find_map(|p| std::str::from_utf8(p).ok())
                .filter(|p| !p.is_empty())
        };
        let default = format!(".{}", tool.name());
        let path = value(variable).map_or_else(
            || paths.home.join(default),
            |raw| expand(raw, &paths.home, env),
        );
        if tool == Tool::Claude
            && let Some(label) = value("ANTHROPIC_BASE_URL").and_then(endpoint_label)
        {
            let model = argv
                .iter()
                .enumerate()
                .find_map(|(i, arg)| {
                    if *arg == "--model" {
                        argv.get(i + 1).copied()
                    } else {
                        arg.strip_prefix("--model=")
                    }
                })
                .or_else(|| value("ANTHROPIC_MODEL"));
            hints.push(Hint {
                launcher: format!("pid {pid}"),
                source: "running process".into(),
                label,
                models: model.into_iter().map(str::to_owned).collect(),
            });
        }
        found.push((tool, path, format!("process {pid}")));
    }
    found.sort_by(|(_, _, a), (_, _, b)| a.cmp(b));
    found
}

fn directories(root: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_name().to_string_lossy().starts_with(prefix) && entry.path().is_dir()
        })
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths
}

fn valid(tool: Tool, path: &Path) -> bool {
    match tool {
        Tool::Claude => path.join("projects").is_dir(),
        Tool::Codex => path.join("sessions").is_dir() || path.join("auth.json").is_file(),
        Tool::Opencode => path.is_file(),
    }
}

#[derive(Default)]
pub struct Discovery {
    pub accounts: Vec<Account>,
    pub notes: Vec<String>,
    pub hints: Vec<Hint>,
}

pub fn discover(paths: &Paths, env: &Env, config: &Config, proc_root: &Path) -> Discovery {
    let home = paths
        .home
        .canonicalize()
        .unwrap_or_else(|_| paths.home.clone());
    let mut candidates = Vec::new();
    for (tool, entries) in [
        (Tool::Claude, &config.discovery.claude_homes),
        (Tool::Codex, &config.discovery.codex_homes),
        (Tool::Opencode, &config.discovery.opencode_dbs),
    ] {
        candidates.extend(
            entries
                .iter()
                .map(|raw| (tool, expand(raw, &paths.home, env), "config".into())),
        );
    }
    let mut result = Discovery::default();
    candidates.extend(rc_candidates(paths, config, env, &mut result.hints));
    candidates.extend([
        (Tool::Claude, paths.home.join(".claude"), "default".into()),
        (Tool::Claude, paths.config.join("claude"), "default".into()),
        (Tool::Codex, paths.home.join(".codex"), "default".into()),
        (
            Tool::Opencode,
            paths.data.join("opencode/opencode.db"),
            "default".into(),
        ),
    ]);
    if config.discovery.scan_home {
        for (tool, _) in VARIABLES {
            let name = tool.name();
            for (root, prefix) in [
                (&paths.home, format!(".{name}")),
                (&paths.config, name.into()),
            ] {
                candidates.extend(
                    directories(root, &prefix)
                        .into_iter()
                        .map(|p| (tool, p, "scan".into())),
                );
            }
        }
    }
    candidates.extend(VARIABLES.iter().filter_map(|(tool, variable)| {
        env.get(*variable)
            .filter(|value| !value.is_empty())
            .map(|raw| (*tool, expand(raw, &paths.home, env), "env".into()))
    }));
    let mut opencode = 0;
    let running = processes(proc_root, paths, env, &mut result.hints, &mut opencode);
    let mut active = BTreeMap::new();
    for (tool, path, _) in &running {
        if let Ok(path) = path.canonicalize() {
            *active.entry((*tool, path)).or_insert(0_u32) += 1;
        }
    }
    candidates.extend(running);
    candidates.sort_by_key(|(tool, _, _)| *tool);
    let ignored: BTreeSet<_> = config
        .discovery
        .ignore
        .iter()
        .filter_map(|raw| expand(raw, &paths.home, env).canonicalize().ok())
        .collect();
    let mut labels = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (tool, path, origin) in candidates {
        let resolved = path.canonicalize().ok().filter(|p| valid(tool, p));
        let Some(resolved) = resolved else {
            if origin != "default" && origin != "scan" {
                result.notes.push(format!(
                    "{} home without data ({origin}): {}",
                    tool.name(),
                    display_path(&path, &home)
                ));
            }
            continue;
        };
        if !seen.insert((tool, resolved.clone())) {
            continue;
        }
        if ignored.contains(&resolved) {
            result
                .notes
                .push(format!("ignored by config: {}", display_path(&path, &home)));
            continue;
        }
        let configured_label = config
            .labels
            .iter()
            .find(|(raw, _)| {
                expand(raw, &paths.home, env).canonicalize().ok().as_ref() == Some(&resolved)
            })
            .map(|(_, label)| label);
        let basename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(tool.name());
        let base = if tool == Tool::Opencode {
            "opencode".into()
        } else if let Some(label) = configured_label {
            label.clone()
        } else if path.parent() == Some(&paths.config) {
            format!("{}-xdg", basename.trim_start_matches('.'))
        } else {
            basename.trim_start_matches('.').into()
        };
        let mut label = base.clone();
        let mut suffix = 2;
        while !labels.insert(label.clone()) {
            label = format!("{base}-{suffix}");
            suffix += 1;
        }
        let (identity, plan) = identity(tool, &path, &paths.home);
        result.accounts.push(Account {
            id: format!("{}:{}", tool.name(), display_path(&resolved, &home)),
            tool,
            home: path,
            label,
            identity,
            plan,
            origin,
            running: if tool == Tool::Opencode {
                std::mem::take(&mut opencode)
            } else {
                active.get(&(tool, resolved)).copied().unwrap_or_default()
            },
        });
    }
    result
}
