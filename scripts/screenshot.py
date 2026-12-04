#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

"""Capture a PNG from the real dashboard renderer using synthetic data."""

import argparse
import html
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

SGR = re.compile(r"\x1b\[([0-9;]*)m")
WIDTH = 160
HEIGHT = 46


def color(code):
    if code < 16:
        return (
            "#000 #800 #080 #880 #008 #808 #088 #ccc "
            "#888 #f00 #0f0 #ff0 #00f #f0f #0ff #fff"
        ).split()[code]
    if code < 232:
        cube = (0, 95, 135, 175, 215, 255)
        index = code - 16
        return (
            f"#{cube[index // 36]:02x}{cube[index // 6 % 6]:02x}{cube[index % 6]:02x}"
        )
    grey = 8 + (code - 232) * 10
    return f"#{grey:02x}{grey:02x}{grey:02x}"


def ansi_html(frame):
    position = 0
    styles = {}
    output = []

    def emit(chunk):
        style = ";".join(f"{key}:{value}" for key, value in styles.items())
        output.append(f'<span style="{style}">{html.escape(chunk)}</span>')

    for match in SGR.finditer(frame):
        if match.start() > position:
            emit(frame[position : match.start()])
        codes = list(map(int, filter(None, match[1].split(";")))) or [0]
        index = 0
        while index < len(codes):
            command = codes[index]
            if command == 0:
                styles.clear()
            elif command == 1:
                styles["font-weight"] = "bold"
            elif command == 39:
                styles.pop("color", None)
            elif (
                command in (38, 48) and index + 2 < len(codes) and codes[index + 1] == 5
            ):
                styles["color" if command == 38 else "background"] = color(
                    codes[index + 2]
                )
                index += 2
            index += 1
        position = match.end()
    emit(frame[position:])
    return "".join(output)


def capture(binary, output, *, width=WIDTH, height=HEIGHT, fixture=None):
    browser = shutil.which("chromium") or shutil.which("google-chrome")
    if browser is None:
        raise SystemExit("Install Chromium or Chrome to capture screenshots")
    flags = ["--demo"] if fixture is None else ["--home", str(fixture), "--no-archive"]
    env = None
    if fixture is not None:
        env = {
            **os.environ,
            "HOME": str(fixture),
            "XDG_CONFIG_HOME": str(fixture / ".config"),
            "XDG_DATA_HOME": str(fixture / ".local/share"),
            "XDG_STATE_HOME": str(fixture / ".local/state"),
        }
        for variable in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
            env.pop(variable, None)
    frame = subprocess.check_output(
        [
            str(binary.resolve()),
            *flags,
            "--once",
            "--redact",
            "--theme",
            "midnight",
            "--width",
            str(width),
            "--height",
            str(height),
            "--tz",
            "Europe/Berlin" if fixture is None else "UTC",
            "--color",
            "always",
        ],
        text=True,
        env=env,
    )
    document = (
        "<!doctype html><meta charset=utf-8>"
        "<style>html,body{margin:0;background:#121212;color:#d0d0d0}"
        "pre{margin:16px;font:14px/17px 'DejaVu Sans Mono',monospace}</style>"
        f"<pre>{ansi_html(frame)}</pre>"
    )
    output = output.resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as scratch:
        path = Path(scratch) / "frame.html"
        path.write_text(document, encoding="utf-8")
        subprocess.run(
            [
                browser,
                "--headless",
                "--no-sandbox",
                "--disable-gpu",
                "--hide-scrollbars",
                "--disable-background-networking",
                "--log-level=3",
                f"--window-size={width * 843 // 100 + 32},{height * 17 + 32}",
                f"--user-data-dir={scratch}/chromium",
                f"--screenshot={output}",
                path.as_uri(),
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )


if __name__ == "__main__":
    arguments = argparse.ArgumentParser(description=__doc__)
    arguments.add_argument("binary", type=Path)
    arguments.add_argument("destination", type=Path)
    args = arguments.parse_args()
    capture(args.binary, args.destination)
