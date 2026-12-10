#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

"""Package an installed Rust binary, replay a legacy archive, and write its checksum."""

import argparse
import hashlib
import json
import os
import platform
import shutil
import sqlite3
import subprocess
import tempfile
import tomllib
from contextlib import closing
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def verify(binary, scratch):
    home = scratch / "home"
    home.mkdir()
    archive = home / "legacy.sqlite"
    account = "claude:old"
    with closing(sqlite3.connect(archive)) as database, database:
        database.executescript((ROOT / "src/schema.sql").read_text(encoding="utf-8"))
        database.execute("INSERT INTO meta VALUES ('schema','7')")
        database.execute(
            "INSERT INTO accounts VALUES (?,'claude','legacy',?,NULL,NULL,1)",
            (account, str(home / "retired")),
        )
        database.execute(
            "INSERT INTO events VALUES ('claude:fixture:req_fixture',1774746000,'claude',"
            "?,'claude-sonnet-4-6','anthropic','/demo','fixture',18,12,10,2,0,0,0)",
            (account,),
        )
    env = {
        **os.environ,
        "HOME": str(home),
        "XDG_DATA_HOME": str(home / "data"),
        "XDG_CONFIG_HOME": str(home / "config"),
        "XDG_STATE_HOME": str(home / "state"),
    }
    for variable in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
        env.pop(variable, None)
    response = subprocess.check_output(
        [
            str(binary),
            "--json",
            "--home",
            str(home),
            "--tz",
            "UTC",
            "--archive",
            str(archive),
            "--account",
            account,
        ],
        text=True,
        env=env,
    )
    snapshot = json.loads(response)
    if (
        snapshot["totals"]["all"]["total"] != 42
        or snapshot["accounts"][0]["id"] != account
        or not snapshot["accounts"][0]["archived"]
    ):
        raise RuntimeError("The installed package failed the legacy archive replay")
    return "PASS: installed executable opened a tokenUsage2 schema-7 archive"


def package(binary, output):
    output.mkdir(parents=True, exist_ok=True)
    metadata = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))[
        "package"
    ]
    machine = {"AMD64": "x86_64", "arm64": "aarch64"}.get(
        platform.machine(), platform.machine()
    )
    system = platform.system().lower()
    version = metadata["version"]
    label = f"tokenrustage-{version}-{system}-{machine}"
    directory = output / label
    directory.mkdir()
    installed = shutil.copy2(binary, directory / binary.name)
    expected = f"tokenusage2 {version}"
    if subprocess.check_output([installed, "--version"], text=True).strip() != expected:
        raise RuntimeError("The binary version differs from the package manifest")
    for name in ("Cargo.lock", "LICENSE", "README.md", "CHANGELOG.md"):
        shutil.copy2(ROOT / name, directory / name)
    shutil.copytree(ROOT / "docs", directory / "docs")
    # Preserve the platform-native mode on extraction.
    archive_type = "zip" if system == "windows" else "gztar"
    artifact = Path(
        shutil.make_archive(str(output / label), archive_type, output, label)
    )
    with tempfile.TemporaryDirectory() as test:
        scratch = Path(test)
        # Input is the archive created above from this directory.
        if archive_type == "gztar":
            shutil.unpack_archive(artifact, scratch, filter="data")
        else:
            shutil.unpack_archive(artifact, scratch)
        result = verify(scratch / label / binary.name, scratch)
    (output / f"{label}.verification.txt").write_text(result + "\n", encoding="utf-8")
    sha = hashlib.sha256(artifact.read_bytes()).hexdigest()
    (output / f"{label}.sha256").write_text(
        f"{sha}  {artifact.name}\n", encoding="utf-8"
    )
    print(result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    package(args.binary.resolve(), args.output.resolve())
