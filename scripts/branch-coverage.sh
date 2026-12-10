#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

nightly='nightly-2026-12-09'
if [[ ${1:-} == --toolchain ]]; then
    printf '%s\n' "$nightly"
    exit
fi
report=${1:-target/branch-coverage.json}
mkdir -p "$(dirname "$report")"
export CARGO_LLVM_COV_TARGET_DIR="${CARGO_LLVM_COV_TARGET_DIR:-target/llvm-branch-cov}"
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Z coverage-options=branch"
cargo "+$nightly" llvm-cov --locked --all-targets --json --output-path "$report"
python3 scripts/check_coverage.py "$report"
