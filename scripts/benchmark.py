#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

"""Compare the release binaries on identical isolated Linux transcript fixtures."""

import argparse
import hashlib
import json
import os
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def generate(home, files, records):
    root = home / ".claude/projects/benchmark"
    root.mkdir(parents=True)
    total_bytes = 0
    digest = hashlib.sha256()
    for file in range(files):
        with (root / f"{file:03}.jsonl").open("wb") as stream:
            for record in range(records):
                identifier = f"{file}-{record}"
                event = {
                    "type": "assistant",
                    "timestamp": "2026-03-29T01:00:00Z",
                    "requestId": f"req_{identifier}",
                    "sessionId": f"session-{file}",
                    "cwd": "/synthetic/project",
                    "message": {
                        "id": identifier,
                        "model": "claude-sonnet-4-6",
                        "content": "x" * 256,
                        "usage": {
                            "input_tokens": 40,
                            "cache_read_input_tokens": 500,
                            "output_tokens": 7,
                        },
                    },
                }
                line = (json.dumps(event, separators=(",", ":")) + "\n").encode()
                stream.write(line)
                digest.update(line)
                total_bytes += len(line)
    return {
        "files": files,
        "events": files * records,
        "bytes": total_bytes,
        "fixture_sha256": digest.hexdigest(),
        "expected_tokens": files * records * 547,
    }


def benchmark(binaries, repetitions, workload, root):
    env = {
        **os.environ,
        "HOME": str(root),
        "TZ": "UTC",
        "LC_ALL": "C.UTF-8",
        "XDG_DATA_HOME": str(root / "data"),
        "XDG_CONFIG_HOME": str(root / "config"),
        "XDG_STATE_HOME": str(root / "state"),
    }
    for variable in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
        env.pop(variable, None)
    all_results = {name: {"cold": [], "warm": []} for name in binaries}
    for iteration in range(repetitions):
        order = list(binaries) if iteration % 2 == 0 else list(reversed(binaries))
        for name in order:
            archive = root / f"{name}-{iteration}.sqlite"
            for phase in ("cold", "warm"):
                metrics = root / "metrics.txt"
                start = time.perf_counter()
                output = subprocess.check_output(
                    [
                        "/usr/bin/time",
                        "-f",
                        "%M",
                        "-o",
                        str(metrics),
                        str(binaries[name]),
                        "--json",
                        "--tz",
                        "UTC",
                        "--home",
                        str(root),
                        "--archive",
                        str(archive),
                    ],
                    env=env,
                )
                elapsed = time.perf_counter() - start
                result = json.loads(output)
                if result["totals"]["all"]["total"] != workload["expected_tokens"]:
                    raise ValueError(
                        f"{name} returned a different total during {phase}"
                    )
                all_results[name][phase].append(
                    {
                        "seconds": elapsed,
                        "peak_rss_kib": int(metrics.read_text()),
                        "events_per_second": workload["events"] / elapsed
                        if phase == "cold"
                        else None,
                    }
                )
    return all_results


def source_lines(repo):
    files = subprocess.check_output(
        ["git", "ls-files", "-z", "src", "tests"], cwd=repo
    ).split(b"\0")
    result = {"production": 0, "tests": 0, "generated": 0, "vendored": 0}
    for name in filter(None, files):
        path = Path(os.fsdecode(name))
        if path.suffix not in (".rs", ".py", ".sql"):
            continue
        category = "tests" if path.parts[0] == "tests" else "production"
        result[category] += len((repo / path).read_bytes().splitlines())
    return result


def compare(args):
    repositories = {
        "python": args.upstream_repo.resolve(),
        "rust": Path(__file__).resolve().parents[1],
    }
    binaries = {
        "python": repositories["python"] / ".venv/bin/tokenusage2",
        "rust": args.rust.resolve(),
    }
    builds = {}
    for name, repo in repositories.items():
        revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=repo, text=True
        ).strip()
        modified = bool(
            subprocess.check_output(
                [
                    "git",
                    "diff",
                    "HEAD",
                    "--",
                    "src",
                    "Cargo.toml",
                    "Cargo.lock",
                    "pyproject.toml",
                ],
                cwd=repo,
            )
        )
        version = subprocess.check_output(
            [binaries[name], "--version"], text=True
        ).strip()
        builds[name] = {
            "revision": revision,
            "uncommitted_code_changes": modified,
            "version": version,
            "source_lines": source_lines(repo),
        }
    wheels = sorted((repositories["python"] / "dist").glob("tokenusage2-0.15.0-*.whl"))
    builds["python"]["wheel_bytes"] = wheels[0].stat().st_size if wheels else None
    builds["python"]["interpreter_version"] = subprocess.check_output(
        [repositories["python"] / ".venv/bin/python", "--version"], text=True
    ).strip()
    builds["rust"]["release_binary_bytes"] = binaries["rust"].stat().st_size
    builds["rust"]["toolchain_version"] = subprocess.check_output(
        ["rustc", "--version"], text=True
    ).strip()
    cpu_lines = Path("/proc/cpuinfo").read_text().splitlines()
    cpu = next(
        (
            line.split(":", 1)[1].strip()
            for line in cpu_lines
            if line.startswith("model name")
        ),
        None,
    )
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        workload = generate(root, args.files, args.records)
        results = benchmark(binaries, args.runs, workload, root)
    summaries = {
        build: {
            phase: {
                measure: {
                    "median": statistics.median(values),
                    "min": min(values),
                    "max": max(values),
                }
                for measure in ("seconds", "peak_rss_kib", "events_per_second")
                if (
                    values := [run[measure] for run in runs if run[measure] is not None]
                )
            }
            for phase, runs in phases.items()
        }
        for build, phases in results.items()
    }
    return {
        "schema_version": 1,
        "workload": workload,
        "command": "<binary> --json --tz UTC --home <fixture-dir> --archive <archive>",
        "environment": {
            "kernel": platform.release(),
            "architecture": platform.machine(),
            "cpu": cpu,
            "logical_cpus": os.cpu_count(),
            "clock": "perf_counter",
            "peak_rss": "GNU time maximum resident set size",
        },
        "builds": builds,
        "repetitions": args.runs,
        "results": results,
        "summaries": summaries,
        "effort": {
            "human_hours": None,
            "agent_runtime": None,
            "model": None,
            "input_tokens": None,
            "output_tokens": None,
            "cached_tokens": None,
        },
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream_repo", type=Path)
    parser.add_argument("rust", type=Path)
    parser.add_argument("report", type=Path)
    parser.add_argument("--files", type=int, default=64)
    parser.add_argument("--records", type=int, default=512)
    parser.add_argument("--runs", type=int, default=7)
    args = parser.parse_args()
    if min(args.files, args.records, args.runs) < 1:
        parser.error("counts must be positive")
    args.report.write_text(json.dumps(compare(args), indent=2) + "\n", encoding="utf-8")
