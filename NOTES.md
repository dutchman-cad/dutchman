# Stored profile measures

## CI failure in PR #1633

Cause: candidate admission in `crates/dutchman-solidcraft/src/history/infer.rs:164`
read only `stored_body_centers`, whose records have `faces: None`
(`crates/dutchman-solidcraft/src/history/mod.rs:267`). The face-count enrichment at
`crates/dutchman-solidcraft/src/history/mod.rs:2053` ran only after mapping had
already accepted the candidate. Thus `profile_bodies_differ` at
`crates/dutchman-solidcraft/src/lib.rs:950` had no stored count to compare and
returned a match, never reaching the inferred, non-final mismatch refusal.

The fixture's location is correct: `ir_wire` deserializes `Vec<HistoryBody>` at
`crates/dutchman-core/src/ir_wire.rs:160` and restores it to `model.history_bodies`
at line 228. The topology and `produced_by` remain typed decoder records; the
fixture does not need a different representation. The regression now asserts
both the decoded face count and its producing feature before conversion.

Fix: enrich the stored bodies before candidate admission, using the same
feature/body-matched topology lookup as checkpoint insertion. This runs only for
inferred profiles at non-final states, preserving the existing policy for other
checks and unknown topology. The existing regression covers equal counts,
unequal counts, and unavailable stored topology.

This CI-fix pass runs no cargo commands, per the brief. Rust compilation and the
history regression still need CI validation. `git diff --check` and
`python3 scripts/changelog.py check` passed for this fix.

## Original implementation notes

- Box centers still come from decoder `body_centers` / `body_centers_exact` properties (`crates/dutchman-solidcraft/src/history/mod.rs:237`). Colon-containing CADIR body IDs are split at the final colon.
- Face counts come from the stored evaluated B-rep: `model.history_bodies`, matched by `produced_by` and topology body ID or `state_of`, with ambiguous matches left unknown (`crates/dutchman-solidcraft/src/history/mod.rs:275`). The count is `nest.topology.faces.len()` (line 305), attached at the existing checkpoint insertion (line 2053). Final geometry is never substituted for an earlier state.
- Final verification obtains volume by evaluating the imported original design alongside history (`crates/dutchman-solidcraft/src/verify.rs:1397`, original evaluation at line 1425). This is an expensive evaluator call, not a stored CADIR property. No such result is already available while mapping these checkpoints, so stored volume remains unknown; face counts are compared whenever matching stored topology exists. No separate volume measurement is added. The existing comparison of available volumes and its unit tests remain intact.
- Removed reads of `body_volumes` and `body_face_counts`: neither is emitted by the pinned decoder.
- Regression (`crates/dutchman-solidcraft/tests/history.rs:21809`) uses `based_cube_changed_later` (line 9498), the existing synthetic stored-B-rep helper. Equal faces admit the whole-sketch candidate; an extra stored face refuses it despite equal centers. Missing topology retains the existing unknown-measure policy.

Validation: cargo fmt completed; changelog check and git diff --check passed. No compilation or Rust tests run on fleet, per lane brief. CI should run the dutchman-solidcraft unit tests and history integration tests, including an_inferred_partial_profile_checks_stored_shape_measures.
