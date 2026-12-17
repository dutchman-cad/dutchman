# Merge main into lane/formats-docs-sync

## Conflict resolution

- `crates/dutchman/tests/cli.rs`: kept main's display-name file list in
  `formats_json_matches_readme_and_guide_tables`. The Markdown renderer uses that
  list; the decoder also accepts `.onshapebundle`, which is not a separate table
  entry. The test still compares every documented row and its conversion wording.
  Retained the branch's formats schema and table sync assertions, plus main's
  golden test and all other automatically merged test changes.
- All other files merged automatically; main's fields, tests, and documentation
  remain alongside the branch's sync coverage.

## Validation

- `cargo fmt --all --check`: passed.
- `python3 scripts/check-doc-anchors.py`: passed; 71 documents, zero broken links.
- `python3 scripts/check-oxford-comma.py`: passed; zero missing commas.
- `git grep -n '^<<<<<<<'`: empty.
- `git diff --check`: passed.

Cargo tests are left for CI, as requested. No GitHub access, commit, or push was
performed.
