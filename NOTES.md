# Block lane: cadmpeg-main switch

Baseline: 631d4587, cadmpeg 20300339a8. Changes are uncommitted. Tests cannot
run on fleet; the status below is code tracing, not a passing-CI claim.
The complete ten-test acceptance is NOT established.

## Changes

- legacy::side_end now encodes to-plane and to-vertex operands rather than
  replacing their extrude with native. extent::extrude_selected projects resolved
  plane constructions, preserving the full frame and both span sides. Point
  limits retain the existing to-vertex refusal. Construction steps, configurations
  and other stated construction options remain refused.
- legacy::offset_datum encodes a resolved signed offset along the unit normal.
- legacy_sketches::region_picks constructs a curve arrangement only for trimmed
  regions. Loop-only selections no longer fail because an arrangement cannot be
  built; their explicit outer and hole boundaries are retained.
- legacy::swept_profile and ops::native_profile preserve a native profile as a
  native profile operand, rather than losing the extrude. This keeps the existing
  refusal and stored-result fallback diagnostics available. No geometry is inferred.

Shared helpers changed minimally: side_end (new endpoint encodings),
region_picks (lazy arrangement), swept_profile (native refusal operand), and
extent::extrude_selected (constructed endpoints). Other feature-kind dispatch
and existing writer/version checks are unchanged.

## Per-test audit

| Test | Change/path and remaining verification |
| --- | --- |
| a_body_split_uses_the_signed_offset_datum_frame | split_cube -> datum_offset_plane -> offset_datum; signed distance -5 along normal (2,0,0) yields x=4. Existing split projector then uses the resolved datum. CI required. |
| a_loft_rail_of_edges_is_refused | NOT FIXED: legacy_sweeps::pick cannot state an empty legacy topological-edge rail; loft becomes native. Needs a faithful typed edge-rail encoding and preservation of the named topological-edge refusal. |
| a_loop_around_another_loop_the_selection_names_is_a_ring_and_a_disc | square_and_disc_history -> region_picks: loop-only selections now bypass arrangement construction. Existing source loop-region regression exercises this without entities. CI must verify redundant outer-loop normalization yields ring and disc. |
| a_sketchless_extrude_whose_body_a_later_fillet_changes_says_why_it_stops | native profile -> typed native pick -> ops::native_profile -> existing mapper/fallback refusal; no whole-feature native fallback. Existing history assertions retain native-profile, absent-sketch and later-body-change reasons. CI required. |
| parallel_plane_ended_extrudes_use_free_to_object_points | plane_ended_extrude -> side_end -> constructed endpoint projection -> existing plane geometry proof; both direction senses and datum variant preserved. CI required. |
| ruled_and_surface_lofts_map_to_what_solidcraft_builds | Existing legacy_sweeps::result encodes sheet output and shape.ruled; loft::normalize retains both. No dedicated repair here. linearize is omitted by the adapter, so complete fidelity remains unresolved and this test is NOT established fixed. |
| split_object_ends_round_trip_like_one_symmetric_sweep | same constructed endpoint path, retaining both planes; existing two-sided writer splitting and release checks remain responsible for output. CI and supported-release replay required. |
| sweeps_solidcraft_would_build_differently_flatten_the_history | NOT FIXED: legacy_sweeps requires section.value to be a pick even for unresolved/generated sections and drops several unsupported controls. Typed SweepSection has no unresolved variant in the pinned schema. Needs a faithful operand/refusal representation; do not replace this with a generic native refusal or drop controls. |
| two_sided_extrudes_reach_an_object_against_the_normal | same endpoint projection with blind and plane ends in either order, preserving direction reversal; existing writer handles against-normal travel. CI required. |
| unsupported_plane_and_vertex_extrude_ends_name_the_blocker | typed plane reaches the existing parallelism check; unresolved point reaches existing to-vertex refusal. Expected reasons unchanged. CI required. |

## Validation

- cargo fmt --all and cargo fmt --all --check: passed.
- git diff --check: passed, including final notes/changelog.
- python3 scripts/changelog.py check: passed.
- Direct rustfmt command unavailable (not on PATH); cargo fmt used instead.
- No builds, tests, generators, buildq jobs, commits or pushes run.
- New production source tests: extent::constructed_limit_tests (frame, span sides,
  construction refusal, unresolved point) and ops::native_profile_tests (native
  operand and context refusal). Adapter tests assert typed limit deserialization
  and signed datum offset. All remain uncompiled and unexecuted.
- CI still needs these source tests, all ten history cases, and supported-release
  SolidCraft round trips. Remaining implementation gaps above need follow-up;
  this is not full acceptance.
