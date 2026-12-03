#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

"""Replay synthetic token logs and exchange SQLite archives with tokenUsage2 v0.15.0."""

import argparse
import json
import os
import sqlite3
import subprocess
import tempfile
from contextlib import closing
from pathlib import Path


def write_jsonl(path, *rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


def generate(home):
    claude = {
        "type": "assistant",
        "timestamp": "2026-03-29T01:00:00Z",
        "requestId": "req_fixture",
        "sessionId": "claude-thread",
        "cwd": "/sample/project",
        "message": {
            "id": "m",
            "model": "claude-sonnet-4-6",
            "usage": {
                "input_tokens": 10,
                "cache_read_input_tokens": 20,
                "cache_creation_input_tokens": 30,
                "output_tokens": 4,
            },
        },
    }
    write_jsonl(home / ".claude/projects/sample/first.jsonl", claude, claude)
    write_jsonl(home / ".claude-copy/projects/sample/copy.jsonl", claude)
    write_jsonl(
        home / ".codex/sessions/rollout-one.jsonl",
        {
            "type": "session_meta",
            "payload": {"id": "codex-fixture", "cwd": "/sample/project"},
        },
        {"type": "turn_context", "payload": {"model": "gpt-5.4"}},
        {
            "type": "event_msg",
            "timestamp": "2026-03-29T01:05:00Z",
            "payload": {
                "type": "token_count",
                "info": {
                    "last_token_usage": {
                        "input_tokens": 100,
                        "cached_input_tokens": 80,
                        "output_tokens": 16,
                    },
                    "total_token_usage": {"total_tokens": 116},
                },
                "rate_limits": {
                    "primary": {
                        "used_percent": 85,
                        "window_minutes": 300,
                        "resets_at": 1800000000,
                    }
                },
            },
        },
    )
    db = home / ".local/share/opencode/opencode.db"
    db.parent.mkdir(parents=True)
    with closing(sqlite3.connect(db)) as connection, connection:
        connection.execute(
            "CREATE TABLE message(id TEXT,time_updated INTEGER,data TEXT)"
        )
        connection.execute(
            "INSERT INTO message VALUES ('open',42,?)",
            (
                json.dumps(
                    {
                        "role": "assistant",
                        "modelID": "machine",
                        "providerID": "ollama",
                        "time": {"created": 1774746900000},
                        "tokens": {
                            "input": 50,
                            "output": 4,
                            "reasoning": 1,
                            "cache": {"read": 8},
                        },
                    }
                ),
            ),
        )
    return claude


def compare(rust, python):
    with tempfile.TemporaryDirectory() as scratch:
        home = Path(scratch)
        claude = generate(home)
        env = {
            **os.environ,
            "HOME": str(home),
            "XDG_DATA_HOME": str(home / ".local/share"),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_STATE_HOME": str(home / ".local/state"),
        }
        for variable in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
            env.pop(variable, None)

        def snapshot(binary, archive):
            output = subprocess.check_output(
                [
                    str(binary),
                    "--json",
                    "--tz",
                    "Europe/Berlin",
                    "--home",
                    str(home),
                    "--archive",
                    str(archive),
                    "--redact",
                ],
                env=env,
                text=True,
            )
            data = json.loads(output)
            for record in data["accounts"]:
                # Process indicators depend on each tool's detector and host environment.
                del record["running"]
            return {
                key: data[key] for key in ("totals", "accounts", "buckets", "breakdown")
            }

        python_archive = home / "python.sqlite"
        rust_archive = home / "rust.sqlite"
        expected = snapshot(python, python_archive)
        assert expected["totals"]["all"]["total"] == 243
        assert snapshot(rust, rust_archive) == expected
        assert snapshot(rust, python_archive) == expected
        # Rust extends a Python-created archive; Python then consumes Rust's offset and rows.
        claude["message"]["id"] = "new"
        claude["requestId"] = "req_new"
        path = home / ".claude/projects/sample/first.jsonl"
        with path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps(claude) + "\n")
        updated = snapshot(rust, python_archive)
        assert updated["totals"]["all"]["total"] == 307
        assert snapshot(python, python_archive) == updated
        assert snapshot(python, rust_archive) == updated
        print("PASS: matching usage reports and two-way SQLite archive exchange")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rust", type=Path)
    parser.add_argument("upstream", type=Path)
    args = parser.parse_args()
    compare(args.rust.resolve(), args.upstream.resolve())
