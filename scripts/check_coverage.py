# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later
"""Validate LLVM coverage counts and the checked-in badge values."""

import json
import re
import sys
from pathlib import Path


def main(report):
    exports = json.loads(report.read_text())["data"]
    readme = Path(__file__).resolve().parents[1].joinpath("README.md").read_text()
    for metric, minimum in (("lines", 100), ("branches", 99)):
        count = sum(export["totals"][metric]["count"] for export in exports)
        covered = sum(export["totals"][metric]["covered"] for export in exports)
        if count <= 0 or not 0 <= covered <= count:
            raise SystemExit(f"Invalid LLVM counts for {metric}: {covered}/{count}")
        observed = f"{100 * covered / count:.2f}"
        print(f"{metric}: {covered}/{count} ({observed}%)")
        if 100 * covered < minimum * count:
            raise SystemExit(f"{metric} coverage is below {minimum}%")
        label = "line" if metric == "lines" else "branch"
        match = re.search(
            rf"img\.shields\.io/badge/{label}%20coverage-([0-9.]+)%25-", readme
        )
        if match is None or match[1] != observed:
            raise SystemExit(f"Set the README {label} coverage badge to {observed}%")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
