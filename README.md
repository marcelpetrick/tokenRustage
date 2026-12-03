# tokenRustage

[![Local Pipeline](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml/badge.svg?branch=main)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml)
[![License: GPL v3 or later](https://img.shields.io/badge/license-GPLv3%20or%20later-blue.svg)](LICENSE)

Rust rewrite of the [tokenUsage2](https://github.com/marcelpetrick/tokenUsage2) terminal dashboard. The executable retains the original name, `tokenusage2`.

The reference is [v0.15.0 at 72dce382](https://github.com/marcelpetrick/tokenUsage2/tree/72dce38282b5a95c11226749b7041fe01aeb8911). Use Python 3.14 and `./localPipeline.sh --noRun` in that checkout to validate and build it. Launch `.venv/bin/tokenusage2 --demo` for synthetic data.

![Dashboard in the midnight theme with redacted synthetic data](media/dashboard.png)

## Development

Install stable Rust with `rustfmt`, `clippy` and `llvm-tools-preview`, ShellCheck, and `cargo install cargo-llvm-cov --locked --version 0.9.2`. Run `./localPipeline.sh` for script linting, formatting, static checks, coverage-instrumented tests, release build and the binary smoke test. GitHub Actions invokes the same script. `scripts/smoke.sh <binary>` checks the version of an already-built release executable.

See the [migration plan](docs/plan.md).

## Local usage

Run `cargo install --locked --path .` to install `tokenusage2`, or build it with
`cargo build --release --locked` and use `target/release/tokenusage2`.

```sh
tokenusage2 --demo
tokenusage2 --doctor --redact
tokenusage2 --json --period week --group backend
tokenusage2 --csv --no-archive
tokenusage2 --once --width 150 --height 46
```

The dashboard reads Claude Code JSONL, Codex CLI JSONL and OpenCode SQLite sources.
It keeps normalized usage in `$XDG_DATA_HOME/tokenusage2/archive.sqlite` and reads
`$XDG_CONFIG_HOME/tokenusage2/config.toml` when present. The corresponding
defaults are `~/.local/share` and `~/.config`. Pass `--home` to choose another
source directory, `--archive` to choose a database, or `--no-archive` for an
in-memory scan. Press `?` for keyboard help and `e` to export the visible view
to `$XDG_DATA_HOME/tokenusage2/exports`. `Shift+R` removes the saved view at
`$XDG_STATE_HOME/tokenusage2/view.json` and restores the default layout.

### Test scripts

- `python3 scripts/terminal_test.py target/release/tokenusage2` drives the
  interactive dashboard using a Unix pseudo-terminal and synthetic data.
  Cargo integration tests call this script on Unix, so Python 3 is required.
- `python3 scripts/reference_check.py target/release/tokenusage2 ../tokenUsage2/.venv/bin/tokenusage2`
  compares JSON reports from identical fixtures and exchanges SQLite archives
  with the pinned Python release.
- `python3 scripts/screenshot.py target/release/tokenusage2 media/dashboard.png`
  captures the actual `--demo --once` view with synthetic, redacted identities.
  It requires Chromium or Chrome and uses DejaVu Sans Mono when available.

## Provider status and reconciliation

Use `--provider-status` or set `enabled = true` under `[provider_status]`
in the TOML configuration to display separate Claude and OpenAI badges. The
dashboard sends unauthenticated requests to their public status pages. The
interactive renderer reads the cached status while a background thread polls.
Use `--no-provider-status` to disable configured polling.

`--doctor` shows the sources of retained Claude totals, including the scale
measured from overlapping transcript days. It compares Codex with the native
`threads.tokens_used` counter on shared threads after their latest compaction.
