# Migration plan

The pinned tokenUsage2 release provides the observable contract for this rewrite. The requested `visions.md` is missing from this checkout and the reference checkout. Its requirements still need to be reconciled against this plan when it is available.

1. Establish the upstream baseline, capture a synthetic reference frame and put a 95% line coverage gate in place.
2. Port source discovery, normalization, deduplication and SQLite archive compatibility, checking all three source formats and retained history.
3. Port the CLI, time buckets, token metrics, pricing, CSV and diagnostic workflows against fixture data.
4. Implement the terminal dashboard, settings, live refresh, quota and alert workflows. Exercise it through a terminal and capture a synthetic screenshot.
5. Build and test the Docker package, publish via GitHub Actions, and check package metadata and targets.
6. Review the complete migration, reconcile the workflow and platform evidence, and verify CI and the published package from a clean checkout.

Linux is the upstream-supported platform. Embedded Linux inherits the Linux workflow where the Rust runtime target and terminal work. Assess macOS and Windows 10 and 11 separately, especially agent locations, terminal input and Linux-specific process discovery. Native and emulated runs are tracked separately.
