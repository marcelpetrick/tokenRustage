#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

find . -path './.git' -prune -o -path './target' -prune -o \
    -type f -name '*.sh' -print0 | xargs -0 shellcheck
ruff check --select E4,E7,E9,F,I,UP scripts
ruff format --check scripts
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo llvm-cov --locked --all-targets --show-missing-lines --fail-under-lines 100 --fail-uncovered-lines 0
cargo build --locked --release
scripts/smoke.sh target/release/tokenusage2
package_dir=$(mktemp -d)
trap 'rm -rf -- "$package_dir"' EXIT
python3 scripts/package.py target/release/tokenusage2 "$package_dir"
scripts/docker-check.sh
git diff --check
