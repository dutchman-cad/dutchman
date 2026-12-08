# Onshape app pacing

Implemented issue #1424's app work on the PR #1508 branch.

Files changed:
- `crates/dutchman-gui/src/onshape.rs`: saved panel pace (0–600 seconds), shared transport validation, paced estimate/fetch option plumbing, and a no-network saved-state-to-options test.
- `crates/dutchman-gui/src/paste.rs`: carry the pace into fetches, including continuation; estimate the current and queued Onshape links before asking to start. Multiple links always require confirmation, even below the usual call threshold.
- `crates/dutchman-gui/src/app.rs`: copy panel state to intake, persist the preference, and show remaining batch calls and approximate pacing time in the approval dialog.
- `crates/dutchman/src/mcp.rs`: `min_interval` already existed in the schema and parser. Extracted option parsing and added a no-network parameter-to-options test, including rejected values.
- `docs/onshape.md`: document the panel setting and existing MCP parameter under Before you fetch.
- `changelog.d/onshape-pace-app.md`: user-facing desktop changes.

Estimate: sum the existing CLI `onshape::estimate` call count for each remaining Onshape link. Document listings can themselves spend up to three calls per link and cache their replies. Optional assembly STEP adds a conservative 22 calls per link (the existing fetch option's documented upper range). The dialog says “about”; pacing time is `(calls - 1) * min_interval`, excluding network/processing time, retries and extra polling. This is an estimate, not a completion deadline. Estimates may overcount duplicate links/cache hits. Subsequent links confirm the remaining queue again; no batch bypass of the call budget was added.

Pacing: no second scheduler or sleep mechanism. FetchOptions.min_interval feeds PR #1508's existing Paced transport and process_last_call record, including across links and estimate/fetch boundaries. Default zero keeps existing transport behavior.

Checks:
- rustfmt --edition 2021 --check on all four changed Rust files: passed (using /var/home/ray/.cargo/bin/rustfmt; the initial PATH lookup was unavailable).
- git diff --check: passed.
- python3 scripts/changelog.py check: passed after selecting the allowed Desktop app heading.
- buildq run dutchman <worktree> -- cargo test -q -p dutchman-gui: queued, no test result; log .lane/test-gui.log.
- buildq run dutchman <worktree> -- cargo test -q -p dutchman: queued, no test result; log .lane/test-cli.log.
- buildq clippy commands for dutchman-gui and dutchman with --all-targets -- -D warnings: refused because the worktree already has two waiting jobs; logs .lane/clippy-gui.log and .lane/clippy-cli.log.

Still to verify: both crate tests and both targeted clippy checks in CI or buildq. No network/API calls, commits or pushes performed. No code or documentation intentionally deferred.
