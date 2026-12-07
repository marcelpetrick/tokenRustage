// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

static CLAUDE_TEMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^claude-\d+$").unwrap());

fn scratch_key(path: &Path) -> Option<String> {
    let parts: Vec<_> = path.iter().filter_map(|part| part.to_str()).collect();
    parts
        .windows(4)
        .find(|chunk| CLAUDE_TEMP.is_match(chunk[0]) && chunk[3] == "scratchpad")
        .map(|chunk| chunk[1].to_owned())
}

fn git_root(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    path.ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .map(Path::to_path_buf)
}

fn path_labels(paths: impl Iterator<Item = PathBuf>) -> BTreeMap<PathBuf, String> {
    let paths: BTreeSet<_> = paths.collect();
    let parts: Vec<_> = paths
        .iter()
        .map(|path| {
            path.components()
                .filter_map(|part| match part {
                    std::path::Component::Normal(x) => x.to_str(),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let mut depth = vec![1; paths.len()];
    loop {
        let labels: Vec<_> = paths
            .iter()
            .zip(&parts)
            .zip(&depth)
            .map(|((path, parts), depth)| {
                if parts.is_empty() {
                    path.to_string_lossy().into_owned()
                } else {
                    parts[parts.len().saturating_sub(*depth)..].join("/")
                }
            })
            .collect();
        let mut collisions = BTreeMap::new();
        for (index, label) in labels.iter().enumerate() {
            collisions.entry(label).or_insert_with(Vec::new).push(index);
        }
        let mut changed = false;
        for group in collisions.into_values().filter(|group| group.len() > 1) {
            for index in group {
                if depth[index] < parts[index].len() {
                    depth[index] += 1;
                    changed = true;
                }
            }
        }
        if !changed {
            let mut used = BTreeSet::new();
            let duplicates: BTreeSet<_> =
                labels.iter().filter(|label| !used.insert(*label)).collect();
            let adjusted: Vec<_> = paths
                .iter()
                .zip(&labels)
                .map(|(path, label)| {
                    if duplicates.contains(label) {
                        path.display().to_string()
                    } else {
                        label.clone()
                    }
                })
                .collect();
            return paths.into_iter().zip(adjusted).collect();
        }
    }
}

fn fallback(raw: &str) -> &str {
    if raw.is_empty() {
        "(unknown)"
    } else if raw.starts_with('(') {
        raw
    } else {
        Path::new(raw)
            .file_name()
            .and_then(|part| part.to_str())
            .unwrap_or(raw)
    }
}

pub struct Projects {
    labels: BTreeMap<String, String>,
}

#[cfg(test)]
#[path = "../tests/support/projects.rs"]
mod tests;

impl Projects {
    pub fn new<'a>(input: impl IntoIterator<Item = &'a str>, temporary: &Path) -> Self {
        Self::from_paths(input.into_iter().collect(), temporary)
    }

    fn from_paths(paths: BTreeSet<&str>, temporary: &Path) -> Self {
        let mut candidates = BTreeMap::<_, BTreeSet<_>>::new();
        for raw in &paths {
            let path = Path::new(raw);
            if path.is_absolute() && scratch_key(path).is_none() {
                for candidate in path.ancestors().filter(|path| path.parent().is_some()) {
                    let encoded = format!(
                        "-{}",
                        candidate
                            .to_string_lossy()
                            .trim_start_matches('/')
                            .replace(['/', '\\'], "-")
                    );
                    candidates.entry(encoded).or_default().insert(candidate);
                }
            }
        }
        let source = |path: &Path| -> Option<PathBuf> {
            let key = scratch_key(path)?;
            let possible = candidates.get(&key)?;
            let roots: BTreeSet<_> = possible.iter().filter_map(|path| git_root(path)).collect();
            if roots.len() == 1 {
                return roots.into_iter().next();
            }
            let mut existing = possible.iter().filter(|path| path.exists());
            let first = existing.next()?;
            existing.next().is_none().then(|| first.to_path_buf())
        };
        let mut resolved = Vec::new();
        for &raw in &paths {
            let path = Path::new(raw);
            let source = source(path);
            let root = git_root(source.as_deref().unwrap_or(path));
            resolved.push((raw, source, root));
        }
        let distinct = path_labels(resolved.iter().filter_map(|(_, _, root)| root.clone()));
        let labels = resolved
            .into_iter()
            .map(|(raw, source, root)| {
                let label = if let Some(root) = root {
                    distinct[&root].clone()
                } else if Path::new(raw).is_absolute() && Path::new(raw).starts_with(temporary) {
                    "(temporary)".into()
                } else if let Some(source) = source {
                    fallback(&source.to_string_lossy()).into()
                } else {
                    fallback(raw).into()
                };
                (raw.into(), label)
            })
            .collect();
        Self { labels }
    }

    pub fn label<'a>(&'a self, raw: &'a str) -> &'a str {
        self.labels
            .get(raw)
            .map_or_else(|| fallback(raw), String::as_str)
    }
}
