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
from contextlib import contextmanager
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
            return seen
    raise AssertionError(f"Missing {label!r} in terminal output: {seen[-1000:]!r}")


@contextmanager
def dashboard(binary, home, *, once=False, terminal_input=True):
    command = [
        binary,
        "--demo",
        "--home",
        str(home),
        "--theme",
        "plain",
        "--no-redact",
        "--interval",
        "0.5",
    ]
    if once:
        command = [binary, "--demo", "--once", "--theme", "midnight"]
    env = {
        **os.environ,
        "TERM": "xterm-256color",
        "XDG_DATA_HOME": str(home / "data"),
        "XDG_STATE_HOME": str(home / "state"),
    }
    master, slave = pty.openpty()
    try:
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 44, 150, 0, 0))
            # Crossterm prefers /dev/tty for dimensions. A new session prevents it
            # from reading the caller's terminal instead of the test PTY on stdout.
            child = subprocess.Popen(
                command,
                stdin=slave if terminal_input else subprocess.DEVNULL,
                stdout=slave,
                stderr=slave,
                env=env,
                start_new_session=True,
            )
        finally:
            os.close(slave)
        try:
            yield master, child
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    finally:
        os.close(master)


def expect_exit(master, child):
    deadline = time.monotonic() + 5.0
    # Finish reading the last frame so the child can exit even if output is buffered.
    final_output = b"".join(read_terminal(master, deadline))
    if child.wait(timeout=max(0, deadline - time.monotonic())) != 0:
        raise AssertionError(
            f"Dashboard failed to quit cleanly: {final_output[-1000:]!r}"
        )
    if b"\x1b[?1049l" not in final_output:
        raise AssertionError("Dashboard exited without leaving the alternate screen")


def exercise(binary, home):
    state = home / "state/tokenusage2/view.json"
    state.parent.mkdir(parents=True)
    state.write_text('{"account":"archived-profile"}', encoding="utf-8")
    with dashboard(binary, home) as (master, child):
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
        expect_exit(master, child)


def exercise_errors_and_interrupt(binary, home):
    exports = home / "data/tokenusage2/exports"
    exports.parent.mkdir(parents=True)
    exports.write_text("export destination is unavailable")
    preferences = home / "state/tokenusage2/view.json"
    preferences.mkdir(parents=True)
    with dashboard(binary, home) as (master, child):
        # A second frame without input verifies that timed refresh redraws.
        expect(master, "refresh every")
        expect(master, "Live feed")
        os.write(master, b" ")
        expect(master, "paused")

        # A focus event should be ignored. Path conflicts make the operation
        # errors reproducible under any user, including root.
        os.write(master, b"\x1b[Ig")
        if "day · tool".encode() not in expect(master, "Preferences:"):
            raise AssertionError("Group change was lost when saving preferences failed")
        # Reset also resumes refresh. Let a full default interval pass while paused
        # and verify that the reset message is visible before the next refresh.
        time.sleep(2.1)
        os.write(master, b"R")
        if "day · account".encode() not in expect(master, "Preferences:"):
            raise AssertionError("Group was not reset when removing preferences failed")
        os.write(master, b"e")
        expect(master, "Export:")
        if (
            not preferences.is_dir()
            or exports.read_text() != "export destination is unavailable"
        ):
            raise AssertionError("The failing operations changed the conflicting paths")
        child.send_signal(signal.SIGINT)
        expect_exit(master, child)


def exercise_stream_modes(binary, home):
    with dashboard(binary, home, once=True) as (master, child):
        output = expect(master, "Timeline")
        output.extend(b"".join(read_terminal(master, time.monotonic() + 5.0)))
        if child.wait(timeout=5.0) != 0 or b"\x1b[38;" not in output:
            raise AssertionError("A one-shot dashboard on a terminal should use color")
    with dashboard(binary, home, terminal_input=False) as (master, child):
        expect(master, "the live dashboard needs a terminal")
        if child.wait(timeout=5.0) != 2:
            raise AssertionError("Expected an error with non-terminal input")


if __name__ == "__main__":
    binary = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory() as scratch:
        exercise(binary, Path(scratch))
    with tempfile.TemporaryDirectory() as scratch:
        exercise_errors_and_interrupt(binary, Path(scratch))
    with tempfile.TemporaryDirectory() as scratch:
        exercise_stream_modes(binary, Path(scratch))
