#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marcel Petrick
# SPDX-License-Identifier: GPL-3.0-or-later

"""Exercise real terminal input and state with a synthetic home in a Unix PTY."""

import errno
import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path


def read_terminal(terminal, deadline):
    while time.monotonic() < deadline:
        timeout = max(0, deadline - time.monotonic())
        if not select.select([terminal], [], [], timeout)[0]:
            return
        try:
            chunk = os.read(terminal, 65536)
        except OSError as error:
            if error.errno == errno.EIO:
                return
            raise
        if not chunk:
            return
        yield chunk


def expect(terminal, label, timeout=5.0):
    """Wait for a complete UTF-8 marker without depending on frame timing."""
    seen = bytearray()
    marker = label.encode()
    for chunk in read_terminal(terminal, time.monotonic() + timeout):
        seen.extend(chunk)
        if marker in seen:
            return
    raise AssertionError(f"Missing {label!r} in terminal output: {seen[-1000:]!r}")


def exercise(binary, home):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 44, 150, 0, 0))
    command = [
        binary,
        "--demo",
        "--home",
        str(home),
        "--theme",
        "plain",
        "--interval",
        "0.5",
    ]
    env = {
        **os.environ,
        "TERM": "xterm-256color",
        "XDG_DATA_HOME": str(home / "data"),
        "XDG_STATE_HOME": str(home / "state"),
    }
    # Crossterm prefers /dev/tty for dimensions. A new session prevents it
    # from reading the caller's terminal instead of the test PTY on stdout.
    child = subprocess.Popen(
        command,
        stdin=slave,
        stdout=slave,
        stderr=slave,
        env=env,
        start_new_session=True,
    )
    try:
        os.close(slave)
        expect(master, "Live feed")
        for keys, label in [
            (b"?", "Keyboard help"),
            (b"\x1b", "Live feed"),
            (b"s", "sources & reconciliation"),
            (b"i", "Marcel Petrick"),
            (b"i", "Live feed"),
            (b"w", "Timeline · week"),
            (b"m", "Timeline · month"),
            (b"d", "Timeline · day"),
            (b"g", "day · tool"),
            (b"b", "by project"),
            (b"v", "tool · fresh"),
            (b"h", "Heatmap"),
            (b" ", "paused"),
            (b"r", "Rescanned"),
            (b"e", "CSV exported"),
            (b"e", "CSV exported"),
            (b"a", "Esc overlays"),
            (b"x", "…@e….test"),
            (b"t", "◆ tokenUsage2"),
            (b"p", "Esc overlays"),
            (b"+", "paused"),
            (b"-", "paused"),
            (b"R", "Factory view restored"),
        ]:
            os.write(master, keys)
            expect(master, label)
        state = home / "state/tokenusage2/view.json"
        if state.exists():
            raise AssertionError("Factory reset left a saved preference file")
        exports = home / "data/tokenusage2/exports"
        for name in ("timeline", "breakdown"):
            if len(list(exports.glob(f"{name}-*.csv"))) != 2:
                raise AssertionError(f"Expected two {name} CSV exports")
        # A periodic refresh could otherwise redraw without a resize event.
        os.write(master, b" ")
        expect(master, "paused")
        fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 10, 40, 0, 0))
        child.send_signal(signal.SIGWINCH)
        expect(master, "enlarge the terminal")
        fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 44, 150, 0, 0))
        child.send_signal(signal.SIGWINCH)
        expect(master, "Live feed")
        os.write(master, b"q")
        deadline = time.monotonic() + 5.0
        # Finish reading the restored frame so the child can process q and exit.
        for _ in read_terminal(master, deadline):
            pass
        if child.wait(timeout=max(0, deadline - time.monotonic())) != 0:
            raise AssertionError("Dashboard failed to quit cleanly")
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
        os.close(master)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as scratch:
        exercise(str(Path(sys.argv[1]).resolve()), Path(scratch))
