# Conversion check progress

Implemented CLI and desktop estimate wording for SolidCraft checking. The existing
format/size and history-choice checking model supplies the cost; uncalibrated or
zero checking durations are explicitly unknown, rather than claiming a short total.
Desktop selections refer to individual check estimates instead of a misleading total.

The existing shared five-second heartbeat covers child evaluation waits. Checking
messages now name SolidCraft and --no-verify. JSON progress gains a message field on
stderr; stdout report fields are unchanged. Added synthetic estimate coverage and a
sleeping shell child test that asserts heartbeat messages during evaluation.
Updated guide, progress JSON documentation, and CLI/desktop changelog fragments.

Validation:
- cargo fmt --all and cargo fmt --all --check run.
- git diff --check run.
- Targeted buildq test refused: public code must use draft GitHub CI.
- Changelog check rejects the brief's explicitly required `### Command line` heading;
  repository validator accepts `### Command line and install`. Required heading retained.

Still to run in CI: Dutchman estimate tests, dutchman-core progress wording tests,
dutchman-solidcraft slow child test, desktop tests, compilation and lint checks.
No commits or pushes made; changes left unstaged for the draft handoff.
