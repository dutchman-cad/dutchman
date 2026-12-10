# Production projection notes

Baseline: 0004b0c4, cadmpeg 20300339a8. Production files only; no fixture or
expectation changes. Rust execution remains unverified on this machine.

- Face extent: typed extrude Faces origin and ToGeometry limits were refused by
  ops.rs and extent.rs. They now become the existing from_face/to_face rows,
  retaining historical input-face selections and translated offsets. The existing
  SolidCraft mapper still proves the geometry and enforces its version gates.
  Unsupported target kinds, missing input topology, and additional limit options
  remain refusals. Synthetic source tests cover start/end preservation, reversed
  spans and negative cases. Historical membership uses the same strict selector
  as body edits rather than selecting faces from the final shape.
- Block: the CI failure a_hole_touching_its_square_from_inside_is_named_by_a_point_between_them
  reports a native record. This label is an extrusion, not necessarily a primitive
  box. legacy.rs extrude requires whole_sketch (only sketch or first-profile
  selection); unsupported profile choices fall back to native before projection.
  Typed extrude and primitive/box already dispatch in ops.rs. Fixture repair is
  outside this lane; no safe production inference can recover discarded operands.
- Hole: solid_edge_holes_keep_metric_threads_and_refuse_unresolved_entries fails
  for partial counterbore/countersink and unresolved entry forms. legacy.rs hole
  returns None for forms it cannot translate, then operation emits native. The
  typed production hole projector already handles partial forms with named mapper
  refusals. Fixture encoding of those forms remains with the fixtures lane.
- Ring: directed_trimmed_revolves_select_the_interior_of_each_half_disc reports
  native. legacy.rs revolve also requires whole_sketch and cannot encode trimmed
  profile selections. Typed revolve already projects selected sketch profiles;
  restoring the typed selection in the fixture is required before it reaches that
  code. No production fallback added.
- Modify: body_mirrors_select_named_bodies_and_keep_the_plane passes a pattern
  with body seeds through the legacy adapter. Its fallback emits native instead of
  the typed pattern record. ops.rs already dispatches pattern; pattern.rs handles
  body seeds and mirror construction. Fixture translation remains outstanding.
- Copies: pattern_refusals_identify_the_unrepresentable_option tests layouts such
  as multi-stage circular, progressive scale and counts above 10000. The adapter
  emits native before these reach pattern projection and the named mapper refusals.
  Typed pattern is already dispatched. Encoding these negative cases without
  discarding the option belongs in the fixtures lane.
- Sheet wall: edge_flanges_refuse_final_body_edge_selections deliberately supplies
  final-body edges. legacy_sweeps cannot encode those as an input selection and
  falls back to native. Typed sheet_metal/flange already dispatches and refuses
  missing historical input edges (source tests in sheet/tests.rs). The negative
  fixture needs typed operands; accepting final edges in production would be wrong.

The six native fallbacks above cannot be repaired from the resulting native
record: their dimensions/selections/options have already been discarded. This
lane intentionally leaves that refusal intact. Fixture repairs and CI replay
are still required to resolve those CI failures; this is not a green-CI claim.

Validation: cargo fmt --all passed; git diff --check passed. The targeted command
buildq run dutchman <worktree> -- cargo test -p dutchman-core design_history::ops::face_extent_tests
was refused (exit 2) by the public-code CI policy. No Rust builds or tests ran.
Draft CI must run the new core source tests (including extent::object_tests),
existing projection coverage, and the SolidCraft history/round-trip regressions
once the independent fixture work is present.
