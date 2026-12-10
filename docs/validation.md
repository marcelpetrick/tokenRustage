# Validation and release evidence

## Comparison on Linux

The [initial run](benchmark-initial.json) and [repeat run](benchmark.json)
record revisions, commands, fixture checksums, timings and memory readings.
The repeat run used seven cold and seven warm JSON snapshots per binary on
32,768 identical synthetic Claude requests. It measured each process from
invocation through JSON output and checked every usage total. The initial run
overlapped other build work and had a wider timing spread.

| Measure | Python v0.15.0 | Rust v0.4.5 |
| --- | ---: | ---: |
| Cold median | 448 ms | 185 ms |
| Cold range | 443–537 ms | 181–189 ms |
| Cold median throughput | 73,170 requests/s | 176,986 requests/s |
| Warm median | 229 ms | 52 ms |
| Warm range | 225–237 ms | 47–55 ms |
| Cold median peak RSS | 50.7 MiB | 25.0 MiB |
| Warm median peak RSS | 54.5 MiB | 24.8 MiB |
| Production lines | 7,116 | 5,588 |
| Test lines | 6,161 | 1,495 |
| Generated or vendored lines in both trees | 0 | 0 |

On this workload, Rust's median cold runtime was 59% lower, warm runtime was
77% lower and warm peak RSS was 55% lower. Auth, parsing and protocol crates,
the bundled SQLite engine and the terminal library account for part of the 21%
reduction in tracked production lines. The Python wheel is 114 kB and
requires a separate Python runtime. The Rust executable is 12.0 MB with
SQLite, TLS and zone data linked in. The release comparison records these
as separate formats. No device-specific size or memory budget was supplied.

The source count includes tracked Python, Rust and SQL lines inside
`src` and `tests`, including comments and whitespace. The machine-readable
reports use null for unavailable effort and token-usage accounting.

## Target coverage

| Target | Environment and evidence | Limits |
| --- | --- | --- |
| Linux AMD64 | Manjaro x86_64 local gates and native Debian Bookworm container, plus native Ubuntu 24.04 GitHub Actions | The GNU dynamic release binary is built against the runner's libc. The Bookworm container supplies its own runtime libraries. |
| Linux ARM64 | Native Ubuntu 24.04 ARM GitHub runner builds and smoke-tests the Debian Bookworm container | ARM64 embedded boards and their terminal drivers have no hardware run in this workspace. |
| Other embedded Linux | Source targets Rust's standard library, reads agent homes and uses user-space terminal IO | No specified device, architecture or packaging budget. No claim for ARMv7 or non-glibc boards. |
| macOS | Native ARM64 macOS runner selected for package and archive replay | Linux `/proc` monitoring is unavailable. Intel macOS and older OS versions require separate verification. |
| Windows 10 and 11 | Native x64 Windows Server 2022 runner selected for package and archive replay as a Windows ABI check | No desktop Windows 10 or 11 test machine is available. Linux `/proc` monitoring is unavailable. |

The upstream project declares Linux support. The additional native package
checks cover the CLI and legacy archive on the recorded runner versions.
The release workflow records a verification text file beside each package.
No emulated or physical embedded-device run is claimed.

## Rust coverage

The Linux pipeline exercises all Cargo targets using LLVM source-based coverage.
It keeps the stable Rust line gate at 100% and uses the pinned nightly compiler
to measure source branches. The branch gate requires at least 99% of the
instrumented branches, calculated from covered and total counts in the
`rust-coverage` workflow artifact. The README badges are checked against those
counts on every run. Platform-specific branches compiled only on macOS or
Windows are exercised by native test jobs and are outside the Linux report.

The branch-coverage baseline at `0699737` was 770 of 816 branch outcomes
(94.36%). The maintenance suite covers 813 of 816 (99.63%), with 100% line
coverage. Added cases exercise the archive checkpoints, future cache formats,
invalid configuration, provider timeouts and terminal behavior.

## Package evidence

The release workflow builds from the lockfile, extracts each platform package
into a new directory and replays a schema-7 archive with the installed
executable. It produces SHA-256 checksums, verification reports and SPDX SBOMs.
The Docker workflow generates SBOMs for both platform images, including Debian
packages and crates declared in the copied Cargo lockfile. SQLite 3.55.0 is
bundled by `libsqlite3-sys` 0.41.0. The crate inventory can include locked
dependencies that are inactive on a given target.

The RustSec review flagged maintenance advisories for Chrono and chrono-tz.
Jiff replaced both, and `cargo audit --deny warnings` passed against the new
lockfile. The crate forbids application-level unsafe code. Native SQLite and
TLS dependencies are included in the packaged dependency inventory.

## Replay commands

- `python3 scripts/benchmark.py ../tokenUsage2 target/release/tokenusage2 report.json`
  generates a JSON comparison on Linux with GNU time. The upstream checkout
  needs its reference virtual environment and package build.
- `python3 scripts/package.py target/release/tokenusage2 dist` prepares a native
  archive, checksum and installed-package replay report in a new output
  directory. CI uses Python 3.15.2 for this replay. The pinned upstream suite
  uses its own Python 3.14 environment.
- `syft scan docker:tokenrustage:local --config .syft.yaml -o spdx-json`
  generates a local SPDX image inventory from the tested image.
