# Default SolidCraft 0.60 merge

- Resolved all ten conflicted files: default target 0.60, newest known 0.61. Git's unmerged index entries remain for the lead to stage.
- Release notes explain the 0.60 opening requirement and choosing 0.52 in the CLI or desktop. Added the CLI release shortcut while retaining executable paths.
- Added older_than_target status and a shared advisory for supported installations older than the selected target. Verification prints it, conversion/desktop reports share it, and doctor file summaries include it.
- Preserved writer gates, automatic installed-version targeting, newer-release behavior, and the 0.18.2 floor. Status classification now checks the full floor including patch.
- Added tests for comparisons, notices, doctor summaries, desktop reports, and CLI argument handling.
- Passed: standalone rustfmt on changed Rust source, python3 scripts/changelog.py check, git diff --check, conflict-marker scan (no matches).
- No cargo commands or runtime tests run, as instructed. Rust compilation and targeted Dutchman, SolidCraft adapter, and desktop tests remain for CI.
- No staging, commit, or push. COMMIT_MSG.txt supplied following the latest instruction; the lead commits the merge.
