# Switch round 6: rest

Status: partial; this change does not resolve the complete assigned set of 251 failure rows.
No runtime pass is claimed. The complete original failure blocks for all 251 assigned rows
were extracted to `.lane/assigned-failure-details.txt` for local diagnosis.

## Changes and expected flips

- Current face extent selections used one named member per resolved face, but replaced every
  target with the same producer. CADIR rejects repeated member targets. Group those identities
  under one producer member and deduplicate resolved identities. Expected to flip all copies of
  `current_extent_faces_name_the_producer_and_keep_each_identity` (the helper is compiled in
  several test targets), and unblock fixture construction for multi-face current limits.
- The sibling edit regression constructs an ordered container without its required `folders`
  and `rollback` fields. Complete that synthetic container. Expected to flip all copies of
  `editing_a_sibling_keeps_the_original_design_operands`.
- `design_user_parameter` stated Fusion unit suffix expressions as neutral expressions. The
  failure log reports trailing `mm` tokens at deserialization. State literal unit expressions
  as Fusion source tokens; keep the reference-bearing neutral expression for `half`.
  Expected to unblock `a_design_of_parameters_alone_is_written_with_its_parameters`.
- `cube_with_circle_profile` projected the requested circle/ring profile before adding its
  circle. An unresolved selection could already have become a native placeholder before the
  second edit. Build the initial square with its existing first profile, add the circle, then
  state the requested profile in that same edit. Expected to unblock
  `a_loop_around_another_loop_the_selection_names_is_a_ring_and_a_disc` and other callers of
  this fixture builder. Runtime verification must establish the full affected set.

## Expectation changes

Only `current_extent_faces_name_the_producer_and_keep_each_identity` changes its expected
shape: one producer pick holds both distinct face identities, rather than two duplicate
producer picks each holding one face. This follows the current schema's unique-member rule;
no face identity is discarded. The full log reports `a member list states a member twice`.
No golden files, refusal strings, geometry expectations, placement expectations, or production
writer behavior were changed.

## Outstanding clusters

The remaining failures have not been fixed or exhaustively assigned to individual root causes.
The assigned inventory is: history.rs 188, assembly.rs 14, tests.rs 12,
topological_edges.rs 8, mod.rs 7, cli.rs 6, legacy.rs 6, helpers.rs 3, index.rs 3,
mcp.rs 3, preflight.rs 1. These counts include the cases above; none has a verified pass yet.

Observed unresolved groups include operation/operand projection and native refusal messages;
feature and sketch chronology/ownership; stored and historical body states; parameter bindings
and sketch relations; profile regions and spatial/topological sweep selections; FreeCAD history
and joint families; and CLI/MCP/index report expectations. These still need code changes and
full assertion analysis before this lane can be considered complete. In particular, the four
changes above must not be interpreted as resolving all failures sharing a file or message.

The excluded blend and edge-pick implementations were not edited.

## Validation

- `git diff --check`: passed.
- `cargo fmt --all --check`: passed (format check only; no build or test).
- No cargo build, clippy, runtime tests, or buildq jobs were run or queued.
- Still required: targeted helper regressions in each consumer; the affected SolidCraft history
  tests and round trips in CI; then the remaining assigned failures. Respect the lane's no-cargo
  rule for runtime validation.
