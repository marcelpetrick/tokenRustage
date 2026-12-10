# tokenRustage

[![Local Pipeline](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml/badge.svg?branch=main)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml)
[![Docker image](https://github.com/marcelpetrick/tokenRustage/actions/workflows/docker.yml/badge.svg)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/docker.yml)
[![Release packages](https://github.com/marcelpetrick/tokenRustage/actions/workflows/release.yml/badge.svg)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/release.yml)
[![Rust](https://img.shields.io/badge/Rust-2024-000000.svg)](https://doc.rust-lang.org/edition-guide/rust-2024/index.html)
[![Line coverage](https://img.shields.io/badge/line%20coverage-100.00%25-brightgreen.svg)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml)
[![Branch coverage](https://img.shields.io/badge/branch%20coverage-99.63%25-brightgreen.svg)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml)
[![License: GPL v3 or later](https://img.shields.io/badge/license-GPLv3%20or%20later-blue.svg)](LICENSE)

Rust rewrite of the [tokenUsage2](https://github.com/marcelpetrick/tokenUsage2) terminal dashboard. The executable retains the original name, `tokenusage2`.

The reference is [v0.15.0 at 72dce382](https://github.com/marcelpetrick/tokenUsage2/tree/72dce38282b5a95c11226749b7041fe01aeb8911). Use Python 3.14 and `./localPipeline.sh --noRun` in that checkout to validate and build it. Launch `.venv/bin/tokenusage2 --demo` for synthetic data.

![Dashboard in the midnight theme with redacted synthetic data](docs/media/dashboard.png)

## Development

Install Rust 1.100.1 or later with `rustfmt`, `clippy` and `llvm-tools-preview`, Python 3.15.2, ShellCheck 0.12.0, Ruff 0.17.7, and `cargo install cargo-llvm-cov --locked --version 0.9.4`. Run `./localPipeline.sh` for script linting, formatting, static checks, coverage-instrumented tests, release build and the binary smoke test. GitHub Actions invokes the same script. `scripts/smoke.sh <binary>` checks the version of an already-built release executable.

Linux CI requires 100% Rust line coverage and at least 99% branch coverage.
The workflow publishes the LLVM report as the `rust-coverage` artifact and checks
the badge values against that report. To run the branch check locally, install the
pinned nightly compiler and run the coverage script:

```sh
rustup toolchain install "$(scripts/branch-coverage.sh --toolchain)" --profile minimal --component llvm-tools-preview
scripts/branch-coverage.sh
```

The stable compiler still builds and tests the native Linux, macOS and Windows packages.

See the [Python and Rust comparison](docs/comparison.md) for dashboard screenshots,
benchmarks, migration effort and remaining gaps. See the [migration plan](docs/plan.md),
[oxidization guide](docs/oxidization.md), [platform checks](docs/validation.md), and [changelog](CHANGELOG.md) for release details.

## Install

Download a native archive for Linux AMD64 or ARM64, macOS ARM64, or Windows x64 from
[GitHub Releases](https://github.com/marcelpetrick/tokenRustage/releases). Each release
includes SHA-256 checksums, SPDX software bills of materials, and platform-specific
verification logs. The archives include the executable and documentation.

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
  with the pinned Python release. On Linux, run it without live agent processes
  or prefix the command with `unshare --user --map-root-user --mount --pid --fork --mount-proc`
  so discovery sees only processes in the test namespace.
- `python3 scripts/screenshot.py target/release/tokenusage2 docs/media/dashboard.png`
  captures the actual `--demo --once` view with synthetic, redacted identities.
  It requires Chromium or Chrome and uses DejaVu Sans Mono when available.
- `scripts/visual_compare.py` captures both releases on the same synthetic
  three-tool fixture at two terminal sizes. See the [matched dashboard review](docs/comparison.md#shared-data-dashboard-review).

## Provider status and reconciliation

Use `--provider-status` or set `enabled = true` under `[provider_status]`
in the TOML configuration to display separate Claude and OpenAI badges. The
dashboard sends unauthenticated requests to their public status pages. The
interactive renderer reads the cached status while a background thread polls.
Use `--no-provider-status` to disable configured polling.

`--doctor` shows the sources of retained Claude totals, including the scale
measured from overlapping transcript days. It compares Codex with the native
`threads.tokens_used` counter on shared threads after their latest compaction.

## Docker

The [Docker workflow](https://github.com/marcelpetrick/tokenRustage/actions/workflows/docker.yml)
builds and smoke-tests Linux AMD64 and ARM64 images before publishing them to
`ghcr.io/marcelpetrick/tokenrustage`. It publishes the Cargo version and commit
SHA and advances `latest` for the current passing `main`.

```sh
docker run --rm -it --network none ghcr.io/marcelpetrick/tokenrustage:latest --demo
```

The example below reads a host Claude home with its original permissions and
persists the dashboard archive in a separate directory. Add equivalent read-only
mounts for `/home/usage/.codex` or `/home/usage/.local/share/opencode` to read
those histories. Set `--config` to a mounted TOML file for additional homes.

```sh
mkdir -p "$PWD/tokenusage2-data"
docker run --rm -it --network none --read-only --user "$(id -u):$(id -g)" \
  --mount "type=bind,src=$HOME/.claude,dst=/home/usage/.claude,readonly" \
  --mount "type=bind,src=$PWD/tokenusage2-data,dst=/data" \
  ghcr.io/marcelpetrick/tokenrustage:latest --archive /data/archive.sqlite
```

For persistent exports and preferences, mount a writable directory and set
`XDG_DATA_HOME` and `XDG_STATE_HOME` inside the container. If you also use
OpenCode with a different `XDG_DATA_HOME`, point `discovery.opencode_dbs` at
its mounted database.

The full local pipeline now requires a running Docker engine and includes a
container smoke test. `scripts/docker-check.sh [image] [--existing]` builds
and verifies the requested image by default, or checks an existing local image
with `--existing`. It checks version and image metadata, ingests a fixture
from a read-only mount and reopens the persisted archive without network access.
`scripts/version.sh` prints the Cargo package version for packaging and CI.

Project grouping collapses nested working directories into their Git worktree
root when that metadata is available. If two repositories share a name, the
dashboard adds enough parent directories to distinguish them. Claude launcher
hints come from shell assignments and recognized running sessions. The
dashboard retains the host and model labels and drops URL credentials.
