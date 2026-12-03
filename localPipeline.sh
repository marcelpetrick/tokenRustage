#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

find . -path './.git' -prune -o -path './target' -prune -o \
    -type f -name '*.sh' -print0 | xargs -0 shellcheck
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo llvm-cov --locked --all-targets --fail-under-lines 95
cargo build --locked --release
scripts/smoke.sh target/release/tokenusage2
git diff --check
scripts/docker-check.sh
