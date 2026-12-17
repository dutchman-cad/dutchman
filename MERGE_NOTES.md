# Merge resolutions

- `crates/dutchman/src/json.rs`: kept main's conversion schema consistency and
  changelog test alongside the branch's strict conversion field inventory test.
  Extended the synthetic inventory fixture with missing geometry so it covers
  main's new conditional serializer fields without excluding any paths.
- `docs/json.md`: kept main's missing geometry inventory entries and schema
  statement, plus the branch's field inventory. Added the part object and every
  nested missing geometry field emitted by the merged serializer, and kept the
  inventory in field order.

Validation: `cargo fmt --all --check`, `python3 scripts/check-doc-anchors.py`
(71 documents, zero broken links), `python3 scripts/check-oxford-comma.py`
(zero missing commas), and `git diff --check` passed. The conflict-marker search
returned no matches. Rust tests are left to CI as requested.
