# CLI integration contract

Existing: `--version` uses BUILD_VERSION; build.rs records an optional commit.
JSON conversion uses dutchman.convert/1 and additive fields. Exit codes were
0 (including ordinary losses), 1 (failure, including partial placements), and
2 (usage or memory refusal). No version subcommand existed.
SolidCraft container.rs assembles the ZIP in memory. Core safe_output writes
via a same-directory tempfile, sync and atomic publication; its existing test
covers failed writes preserving an old destination. Only share downloads,
watch and sync installed cancellation handlers; ordinary conversion did not.

Added: version --json build/schema/format discovery, explicit /1 stability
promise and shape test, code 3 for partial output, shared temporary-output
cleanup on handled cancellation, absent-destination failure and Unix signal
tests, integration documentation and changelog.

Uncatchable termination (including Windows TerminateProcess) cannot clean
scratch files, but cannot publish a partially written destination. A signal
racing final publication may leave a complete output. Publication is per file,
not a transaction spanning companion designs and reports.
