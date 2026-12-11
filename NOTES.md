# SolidCraft 0.60 default

Changed places:

- `crates/dutchman-solidcraft/src/verify.rs`: default minor is 0.60; remove the old performance explanation and pin the default in the consistency test.
- `crates/dutchman/src/json.rs`: no-CLI target and newer-installed-version notice expectations now name 0.60.
- `crates/dutchman-gui/src/updates/sources/solidcraft.rs`: exercise the actual default and newest constants in the matching-default test.
- `crates/dutchman-solidcraft/tests/history.rs`: update the default-target comment to 0.60.
- `README.md` and `docs/guide.md`: describe the next release without a release-number promise; target 0.60 by default and retain older targets.
- `docs/command-line.md`: default version, fallback, and detected-version example.
- `docs/desktop.md`: selector default and update offers when the default matches the newest release.
- `docs/json.md`: built-in default and target-selection documentation.
- `docs/mcp.md`, `docs/web.md`, `docs/install.md`, and `docs/freecad.md`: default-version descriptions.
- `docs/history.md`: current default and removal of obsolete default statements in release descriptions.
- `docs/ARCHITECTURE.md` and `docs/releasing.md`: shared default constant documentation.
- `skills/dutchman-converting/SKILL.md`: default-target guidance.
- `changelog.d/default-solidcraft-060.md`: user-facing default change.
- `NOTES.md`: change and validation record.
- `COMMIT_MSG.txt`: proposed title and commit body.

Test expectations moved:

- `target_window_bounds_and_default_are_consistent`: add an explicit 0.60.0 default assertion so the selected release is pinned.
- `installed_version_notices_are_pure_and_non_blocking`: a newer installed 0.61 reports designs written for 0.60 instead of 0.52.
- `solidcraft_versions_report_target_found_and_absence`: no CLI and no explicit target reports 0.60 instead of 0.52.
- `when_the_default_is_the_newest_behavior_is_unchanged`: use production constants; 0.60 is current and an installed 0.52 is offered 0.60 (previously synthetic 0.53).
- No format expectations moved: Dutchman still writes design format 23, including for 0.60. Explicit older-target tests, writer gates, the 0.18.2 floor, plugin minimum, and support window remain intact.
- CLI help, MCP schema descriptions, and GUI picker use shared target selection without a hard-coded 0.52 default.

Validation:

- `python3 scripts/changelog.py check`: passed.
- `python3 scripts/check-american-english.py`: passed.
- `git diff --check`: passed.
- `python3 scripts/check-oxford-comma.py`: blocked; this script is absent from the worktree. No replacement checker was invented.
- Cargo was not run, as required for this lane. Rust tests and formatting remain for CI, including dutchman-solidcraft, dutchman, and dutchman-gui tests noted above.
