# Sketch-family translation

Inspected the design types at Cargo.lock's cadmpeg revision 20300339 and the
switch projection. No Cargo commands, commits, pushes, or git metadata changes.

Implemented:
- `legacy_sketches.rs`, with one module declaration and one post-translation hook
  in legacy.rs. Carries horizontal/vertical, binary geometric relations, equal,
  fixed, length, angle and radial dimensions. Dimensions bind parameter IDs.
  Relations without a direct conversion remain named native relations.
- Selected profile indices become cadmpeg sketch-region boundary picks, including
  multiple picks from one sketch. The projection builds profile rows and restores
  the selected profile indices for extrusions and revolutions.
- Stored output evaluations for features with complete final body outputs or a
  saved historical body. Historical topology is placed after its producer.
- Projection of supported planar constraints into model-history rows.
- Two focused translator unit tests and a History changelog fragment.

CI failure evidence addressed (not confirmed passing):
- `history::a_list_of_profile_loops_leaves_unused_curves_construction`: preserve
  selected boundary picks rather than replacing profile zero with the whole sketch.
- `history::extrude_output_consumed_by_a_later_join_keeps_its_history_binding_and_replays`:
  store the historical output topology in an evaluation after its producer.
- `history::a_converted_dimension_drives_the_geometry_in_solidcraft` is a related
  fixture checked in source: parameter-bound dimensions now survive translation;
  no matching failure row was found in the supplied failures.tsv.

Remaining work in the requested family:
- Endpoint-locus constraints need helper entities/roles; these currently remain
  native relations. General distance axes and literal dimensions are not covered.
- Point-picked faces, historical face selections, feature input topologies and
  partial source-output body sets still need translation. Existing hole handling
  remains unchanged. This is an incomplete part of the brief, not a machine block.
- Region fragment and hole-boundary selections require additional projection work;
  this patch covers the complete entity boundaries the legacy profile lists state.
- Stored evaluations need CI validation against state resolution and replay;
  no claim that the named history failures now pass.

Checks:
- Direct rustfmt on changed Rust files: passed (stable toolchain executable).
- rustfmt --check on the new module and changed projection files: passed.
- python3 scripts/changelog.py check: passed after fixing the fragment heading.
- No Cargo builds or tests run, per the job instruction. CI must run focused
  translator tests, core projection tests, and SolidCraft history/replay tests.
