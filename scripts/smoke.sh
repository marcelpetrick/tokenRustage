#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
binary=${1:?pass the release binary}
version=$("$binary" --version)
[[ $version =~ ^tokenusage2\ [0-9]+\.[0-9]+\.[0-9]+$ ]]
