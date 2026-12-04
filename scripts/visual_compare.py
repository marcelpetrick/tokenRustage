#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

"""Capture both release dashboards on the same recent three-tool fixture."""

import argparse
import json
import sqlite3
import tempfile
from contextlib import closing
from datetime import UTC, datetime, timedelta
from pathlib import Path

from reference_check import generate, write_jsonl
from screenshot import capture


def prepare_fixture(home):
    generate(home)
    now = datetime.now(UTC)
    midnight = now.replace(hour=0, minute=0, second=0, microsecond=0)
    anchor = max(midnight, now - timedelta(minutes=10)).replace(microsecond=0)
    for path in home.rglob("*.jsonl"):
        frames = [json.loads(line) for line in path.read_text().splitlines()]
        rows = [frame for frame in frames if "timestamp" not in frame]
        for day in reversed(range(6)):
            stamp = (anchor - timedelta(days=day)).isoformat()
            for frame in frames:
                if "timestamp" not in frame:
                    continue
                row = json.loads(json.dumps(frame))
                row["timestamp"] = stamp
                if "requestId" in row:
                    row["requestId"] += str(day)
                    row["message"]["id"] += str(day)
                else:
                    payload = row["payload"]
                    payload["info"]["last_token_usage"]["input_tokens"] += day * 12
                    payload["info"]["total_token_usage"]["total_tokens"] = (
                        6 - day
                    ) * 200
                    payload["rate_limits"]["primary"]["resets_at"] = (
                        int(now.timestamp()) + 3600
                    )
                    payload["rate_limits"]["secondary"] = {
                        "used_percent": 42,
                        "window_minutes": 10080,
                        "resets_at": int(now.timestamp()) + 86400,
                    }
                rows.append(row)
        write_jsonl(path, *rows)
    db = home / ".local/share/opencode/opencode.db"
    with closing(sqlite3.connect(db)) as connection, connection:
        (sample,) = connection.execute(
            "SELECT data FROM message WHERE id='open'"
        ).fetchone()
        data = json.loads(sample)
        data["time"]["created"] = int(anchor.timestamp() * 1000)
        connection.execute(
            "UPDATE message SET data=? WHERE id='open'", (json.dumps(data),)
        )


def compare(rust, upstream, output):
    with tempfile.TemporaryDirectory() as scratch:
        home = Path(scratch)
        prepare_fixture(home)
        for name, binary in [("python", upstream), ("rust", rust)]:
            for width, height in [(160, 46), (80, 28)]:
                capture(
                    binary,
                    output / f"{name}-{width}.png",
                    width=width,
                    height=height,
                    fixture=home,
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rust", type=Path)
    parser.add_argument("upstream", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    compare(args.rust, args.upstream, args.output)
