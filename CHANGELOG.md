# Changelog

## 0.4.21

Compare canonical paths in the Codex discovery test so Windows short and
long path spellings are treated as the same directory.

## 0.4.20

Enforce 99% branch coverage on Linux alongside the 100% line gate. Add
regression tests for archive recovery, provider polling, configuration and
terminal input. Keep factory-reset notices visible and ignore empty launcher
model names. Run the full quality gate before publishing tagged releases.

## 0.4.19

Consolidate documentation and screenshots under docs and include them in
native archives. Document where to download the platform packages.

## 0.4.18

Update Jiff, rusqlite, Serde, WalkDir and Ruff, and refresh the Rust lockfile.

## 0.4.17

Test the `NO_COLOR` behavior with an explicit environment so the coverage result
is independent of the shell that runs the pipeline.
Update serde_json to 1.0.157 for RUSTSEC-2026-0649.

## 0.4.16

Require 100% Rust line coverage on Linux. Add regression tests for archive
migration and recovery, failed I/O, source discovery, rendering and terminal
interactions.

## 0.4.15

Update memchr, serde_json, ureq and the coverage tool to their current stable
releases. Keep the existing rustls ring provider for the status client.

## 0.4.14

Keep quota columns aligned in compact terminals, restore account names and
older dates in the live feed, and show breakdown totals and sub-cent costs.
Label the selected timeline value and include a matched dashboard comparison.

## 0.4.13

Pin direct dependencies and CI actions. Update Ctrl-C handling, lint and
coverage tools, and artifact download to their current stable releases.

## 0.4.12

Document the Python and Rust comparison with fresh benchmarks, dashboard
captures, recorded migration effort and remaining gaps.

## 0.4.11

Drain pending terminal output before waiting for the dashboard to quit in the
interactive test, including on macOS.

## 0.4.10

Isolate the interactive test from the caller's terminal and check resize in
both directions while refresh is paused. Scope the archive replay to its
fixture account so other running agents cannot change its results.

## 0.4.9

Verify session breakdowns with a fixed clock, including when a demo run begins
at local midnight and its current day has no requests yet.

## 0.4.8

Close the package replay's SQLite handle before cleaning up its temporary
directory on Windows.

## 0.4.7

Read archived accounts, quotas, usage and copy counts from one database
snapshot. Distinguish session IDs that share an eight-character prefix and
sanitize diagnostic terminal output.

## 0.4.6

Add native package checks, release archives, checksums and software bills of
materials. Record a repeatable comparison with Python v0.15.0.

## 0.4.5

Migrate calendar arithmetic and time-zone handling to Jiff. Verify repeated
and skipped hours on daylight-saving transition days.

## 0.4.4

Protect unrelated SQLite databases, reconcile older account paths and tolerate
transcripts that change during indexing.

## 0.4.3

Resolve Claude backend hints, count active agent sessions and group nested
working directories by Git worktree.

## 0.4.2

Build non-root Linux AMD64 and ARM64 images and publish successful builds to
GitHub Container Registry.

## 0.4.1

Add opt-in public provider status and reconciliation against Codex native
thread counts and Claude retained totals.

## 0.4.0

Ship the color terminal dashboard with preferences, keyboard navigation,
quota bars, timeline, breakdown, live feed, heatmap and CSV exports.

## 0.3.0

Expose normalized usage through the original executable name and command-line
options. Include JSON, CSV, diagnostics and standard-rate pricing.

## 0.2.0

Preserve legacy SQLite history and add incremental ingestion with deduplication
and retained Claude daily totals.

## 0.1.1

Discover local installations and read the original TOML configuration.

## 0.1.0

Normalize Claude Code, Codex CLI and OpenCode usage records.

## 0.0.1

Set up Cargo, the GPL license and the shared local pipeline and CI checks.
