# SolidCraft 0.61 support

Done: recognize 0.61 as newest; extend target, writer compatibility, CLI/JSON and
GUI notice tests; let the existing newest round-trip CI job select 0.61 while
keeping its separate 0.18.2 job. Update README, guide, JSON/MCP documentation,
format compatibility history, related documentation and converting skill; add
a changelog fragment. Default remains 0.52; older versions and writer gates remain.

## Files touched

- `.github/workflows/ci.yml`
- `README.md`
- `crates/dutchman-gui/tests/ui.rs`
- `crates/dutchman-solidcraft/src/document.rs`
- `crates/dutchman-solidcraft/src/verify.rs`
- `crates/dutchman-solidcraft/tests/assembly.rs`
- `crates/dutchman/src/json.rs`
- `crates/dutchman/src/main.rs`
- `docs/ARCHITECTURE.md`
- `docs/command-line.md`
- `docs/desktop.md`
- `docs/freecad.md`
- `docs/guide.md`
- `docs/history.md`
- `docs/install.md`
- `docs/json.md`
- `docs/mcp.md`
- `docs/testing-your-library.md`
- `docs/web.md`
- `skills/dutchman-converting/SKILL.md`
- `changelog.d/solidcraft-0.61.md`
- `NOTES.md`
- `COMMIT_MSG.txt`

## Comparison with #1591

- Only 0.61 is added: #1591 added both 0.59 and 0.60, already present here.
- There is no separate saved-design-format mapping in #1591 or the writer.
  Follow its compatibility-test comment and docs/history.md approach: 0.61 saves
  design format 88 and drawing format 23; Dutchman keeps design format 23.
- The previous release history stays intact. Add 0.61's compatibility note rather
  than reusing 0.60's feature notes. No command or CLI changes affect our output.
- Newer-version notice fixtures now use 0.62, since 0.61 is supported.
- CI already resolves its newest matrix entry from NEWEST_SOLIDCRAFT; only that
  constant and its CI comment need updating. Keep the floor job unchanged.

## Validation

- git diff --check: passed.
- python3 scripts/check-test-accept.py: passed.
- python3 scripts/changelog.py check: passed.
- Static comparison: production verify.rs unchanged except newest constant;
  default 0.52 and opens-in floor 0.18.2 preserved.
- scripts/solidcraft-window.sh --print: blocked by DNS failure fetching releases;
  the live rolling-window oldest could not be independently checked.
- python3 scripts/check-version-gates.py --base HEAD: blocked by the same DNS failure.
- Standalone rustfmt --check: unavailable (executable not found).
- No cargo run, as requested. Rust formatting, compilation, Clippy, Rust tests,
  script unit tests and SolidCraft 0.61/floor round trips remain for CI.

Changes are unstaged and uncommitted for the lane runner.
