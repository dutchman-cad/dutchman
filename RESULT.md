# Result

- PR: not opened yet (draft PR to be opened from the fork branch once CI-ready; title "Let Onshape fetches run at a slower pace"). Text is in LANE-PR-BODY.md, commit message in COMMIT_MSG.txt.
- Proved: nothing run locally (no cargo/rustfmt here). Tests added in crates/dutchman/tests/onshape.rs with a virtual-clock mock.
- Left: build/test via CI or buildq (cargo fmt, clippy, tests); open draft PR; desktop app control and X-Rate-Limit-Remaining pacing are follow-ups.
