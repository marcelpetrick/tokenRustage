# tokenRustage

[![Local Pipeline](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml/badge.svg?branch=main)](https://github.com/marcelpetrick/tokenRustage/actions/workflows/local-pipeline.yml)
[![License: GPL v3 or later](https://img.shields.io/badge/license-GPLv3%20or%20later-blue.svg)](LICENSE)

Rust rewrite of the [tokenUsage2](https://github.com/marcelpetrick/tokenUsage2) terminal dashboard. The executable retains the original name, `tokenusage2`.

The reference is [v0.15.0 at 72dce382](https://github.com/marcelpetrick/tokenUsage2/tree/72dce38282b5a95c11226749b7041fe01aeb8911). Use Python 3.14 and `./localPipeline.sh --noRun` in that checkout to validate and build it. Launch `.venv/bin/tokenusage2 --demo` for synthetic data.

## Development

Install stable Rust with `rustfmt`, `clippy` and `llvm-tools-preview`, ShellCheck, and `cargo install cargo-llvm-cov --locked --version 0.9.2`. Run `./localPipeline.sh` for script linting, formatting, static checks, coverage-instrumented tests, release build and the binary smoke test. GitHub Actions invokes the same script. `scripts/smoke.sh <binary>` checks the version of an already-built release executable.

See the [migration plan](docs/plan.md).
