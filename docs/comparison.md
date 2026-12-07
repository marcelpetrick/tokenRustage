# tokenUsage2 Python and Rust comparison

## Shared-data dashboard review

These captures compare Python **v0.15.0** and Rust **v0.4.16** on the same
six-day fixture with Claude, Codex and OpenCode requests. Both show 243 tokens
today and the same three model totals. The wide view shows account names and
dates in the Rust live feed, a selected timeline value, a breakdown total and
sub-cent costs. Rust keeps both quota windows visible and aligned at 80 columns.
Python uses some of that space for idle time and the per-minute rate.

| Terminal | Python v0.15.0 | Rust v0.4.16 |
| --- | --- | --- |
| 160×46 | [![Python dashboard at 160 columns](../media/comparison/python-160.png)](../media/comparison/python-160.png) | [![Rust dashboard at 160 columns](../media/comparison/rust-160.png)](../media/comparison/rust-160.png) |
| 80×28 | [![Python dashboard at 80 columns](../media/comparison/python-80.png)](../media/comparison/python-80.png) | [![Rust dashboard at 80 columns](../media/comparison/rust-80.png)](../media/comparison/rust-80.png) |

On this fixture, the Rust dashboard preserves the main workflow and the
reported totals. The Rust layout uses a separate status line and shows full
model names in the breakdown at both sizes. The palettes differ, and at
160 columns the Rust timeline marks its midpoint at 122 while the Python
timeline marks it at 130. The captures exercise rendering at fixed sizes.
The Rust PTY tests cover interactive navigation.
On this fixture, the exported seven-day cost differs by one floating-point
rounding step, with the same displayed estimate.

To regenerate the matched screenshots on Linux, build the release, install the
pinned Python reference and run the capture script in a PID namespace so discovery
sees only the fixture. The script uses Chromium or Chrome.

```sh
unshare --user --map-root-user --mount --pid --fork --mount-proc \
  python3 scripts/visual_compare.py target/release/tokenusage2 \
  ../tokenUsage2/.venv/bin/tokenusage2 /tmp/tokenrustage-visual
```

## Original comparison baseline

Compared on December 4, 2026. The baseline is Python tokenUsage2 **v0.15.0**
(`72dce38`). The Rust build is tokenRustage **v0.4.11** (`c8349c4`). Both use
the `tokenusage2` executable name. Their `--help` output lists the same long
option names. The pinned fixture replay matched JSON totals, accounts, buckets
and breakdown, and both versions could extend and reopen the same SQLite archive.
[Compatibility replay](https://github.com/marcelpetrick/tokenRustage/actions/runs/47299379288)

## Dashboards running in demo mode

Both captures come from the release executables with `--demo --once --redact`,
the midnight theme, a 160×46 terminal, Europe/Berlin time and DejaVu Sans Mono.
Each executable generated its own synthetic data, so compare the layout and
labels here. The shared-fixture replay checks the reported numbers separately.

| Python v0.15.0 | Rust v0.4.11 |
| --- | --- |
| [![Python dashboard showing accounts, stacked usage, model breakdown and live feed](../media/upstream-v0.15.0.png)](../media/upstream-v0.15.0.png) | [![Rust dashboard showing the same four panels with plan and project columns](../media/dashboard.png)](../media/dashboard.png) |

Both views place account quotas above a stacked timeline and show the breakdown
beside the live feed. The Python view shows account names in the feed and bars
beside the breakdown percentages. The Rust view shows projects in the feed,
plan and all-time usage in the accounts panel, and a route column in the breakdown.
The Python chart also shows a midpoint tick and a longer run of daily columns
at this width. Click either screenshot to read it at full size.

## Performance and size

Seven cold and seven warm JSON snapshots per executable on the same Linux x86-64
host with an Intel Core i9-12900H. Both processed 32,768 identical synthetic
Claude requests across 64 files and returned the expected 17,924,096 tokens on
every run. Cold starts with a new SQLite archive. Warm reopens that archive.
The operating system file cache was left in place. Peak RSS is measured per
process with GNU `time`. [Raw runs, environment and fixture checksum](benchmark-0.4.11.json)

| Measure | Python v0.15.0 | Rust v0.4.11 | Rust change |
| --- | ---: | ---: | ---: |
| Cold runtime, median (range) | 518 ms (503–553) | 207 ms (202–268) | 60% lower |
| Warm runtime, median (range) | 270 ms (251–272) | 54 ms (51–56) | 80% lower |
| Cold throughput, median | 63,278 requests/s | 158,292 requests/s | 2.50× |
| Cold peak RSS, median | 49.5 MiB | 24.2 MiB | 51% lower |
| Warm peak RSS, median | 53.5 MiB | 24.2 MiB | 55% lower |
| Tracked production lines | 7,116 | 5,650 | 21% fewer |
| Tracked test lines | 6,161 | 1,552 | 75% fewer |
| Distribution size | 114 kB wheel | 12.0 MB release executable | Different package formats |

Line counts cover tracked Python, Rust and SQL in `src` and `tests`, including
comments and blank lines. Neither tree had generated or vendored lines in that
count. The wheel requires a Python installation. The Rust executable includes
SQLite, TLS and time-zone data. Earlier measurements against Rust v0.4.5 remain
available for comparison. [Earlier benchmark runs](validation.md#comparison-on-linux)

Run the benchmark from the repository root with the pinned Python release
installed in `../tokenUsage2/.venv` and a Rust release build in `target/release`.
The Linux PID namespace keeps live agent processes out of discovery.

```sh
unshare --user --map-root-user --mount --pid --fork --mount-proc \
  python3 scripts/benchmark.py ../tokenUsage2 target/release/tokenusage2 report.json
```

## Migration effort

The initial port and verification took **59m 19s** from the first recorded
Codex turn. The full span through the verified v0.4.11 handoff was **10h 38m**,
including idle time between sessions and a quota interruption. Summed time inside
recorded root-agent turns and subagent turns was **1h 41m 38s**. That sum includes
tool and CI waits inside turns and counts concurrent subagents individually.

| Work through the v0.4.11 handoff | Recorded turn time | Input tokens | Cached input | Output tokens |
| --- | ---: | ---: | ---: | ---: |
| Initial port, validation and publishing | 59m 19s | 40,474,985 | 40,191,360 | 132,575 |
| Status recheck and first fix attempt | 5m 43s | 2,828,908 | 2,145,024 | 978 |
| Diagnostic subagents after the first attempt | 1m 02s | 2,907,651 | 2,878,464 | 1,042 |
| Pipeline and release fixes after resuming | 27m 24s | 14,846,628 | 14,703,232 | 21,871 |
| Review and mutation-test subagents | 8m 11s | 5,895,856 | 5,745,664 | 15,059 |
| **Total** | **1h 41m 38s** | **66,954,028** | **65,663,744** | **171,525** |

The totals come from cumulative Codex session counters for two root threads and
six subagent threads using `gpt-6.2-sol`. Root-thread totals were split at turn
boundaries. Forked copies of parent turn records were excluded from duration.
Cached input is included in input, leaving **1,290,284 uncached input tokens**.
Output includes **44,752 reasoning tokens**. Total recorded input plus output
was **67,125,553 tokens**. The counters include retries and repeated context.
Human hours, the original Python project's development effort and monetary cost
are unknown. This accounting ends at the v0.4.11 handoff and excludes work on
this comparison.

## Remaining gaps

| Gap | Current evidence |
| --- | --- |
| Original vision sign-off | `visions.md` was absent from both checkouts. The workflow inventory uses `oxidization.md` and the pinned Python release. |
| Visual and interaction parity | The matched screenshots highlight remaining layout and palette differences. The Rust PTY replay covers navigation, overlays, resize, reset and CSV export. A frame-by-frame interactive comparison across both tools remains unverified. |
| Broader data and performance evidence | The compatibility replay covers synthetic inputs from all three tools and archive exchange. The performance benchmark measures one Claude workload. Interactive latency and performance on large mixed-tool archives remain unmeasured. |
| Target hardware | Native runners cover Linux AMD64 and ARM64, macOS ARM64 and Windows Server 2022 x64. Intel macOS, desktop Windows 10 and 11, and physical embedded Linux hardware remain unverified. Linux `/proc` session discovery is unavailable on macOS and Windows. |
| Test strength | Rust v0.4.16 covers all 4,534 LLVM-measured lines on Linux. Focused mutation testing caught six changes, including an inverted schema migration guard. A seventh change retried a failed CSV export until the test timed out. A repository-wide mutation score is unavailable. |

Platform limits and release evidence are recorded in [validation.md](validation.md).
