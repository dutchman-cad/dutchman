# Switch round 8: sw8-hole

Grouping was computed by `.lane/cluster.py` from the assigned TSV (28 rows),
with per-test membership saved in `.lane/clusters.tsv`. These are symptom
clusters refined by source inspection, not results from a fresh test run.
The round 7 cluster table was read first.

| Count | Cluster | Cause / disposition |
| ---: | --- | --- |
| 11 | Hole document position / ordering | Null fields, or extrude where the hole is expected. The tests mostly index features[3]; ordering and sketch emission need a runtime document trace. No expectations changed. |
| 9 | Whole and trimmed region projection | design_history/sketch.rs builds profile rows from only region.outer and selected() emits sketch_profiles, losing holes and trimmed-boundary identity. Shared with the sketch lane; needs a coordinated region representation fix, not changed expectations. |
| 5 | Earlier cap proof | hole.rs required exactly one stored sketch profile. A whole-sketch design pick can have zero stored regions. Fixed by checking all non-construction boundary curves against the candidate cap; duplicate matching edges are rejected. |
| 1 | Native Inventor constraint operands | The source supplies native design relations without resolved neutral operands. Projection retains a native refusal; the needed neutral relation belongs upstream. |
| 1 | Hole adapter native fallback | holes_refuse_unproven_faces_and_unsupported_geometry: taper_angle is not an accepted fixture-adapter key, so operation() falls back to native before the hole mapper. A typed equivalent must be established rather than silently dropping taper. Unchanged. |
| 1 | Composite mirror pattern seed | later_patterns_can_select_a_whole_composite_mirror_result belongs to pattern seed resolution (pattern lane). Unchanged. |

## Implemented

`history/hole.rs::earlier_cap` accepts a whole-sketch profile with no stored
regions only when every non-construction boundary curve is a line matching one
distinct candidate cap edge. Point and reference-line entities are excluded as
in the profile mapper. Existing extrusion extent, direction, start, new-body,
face alignment, feature order and version checks remain in place. Explicit
multiple profiles and partial region selections retain the existing refusal.

Added a unit regression that proves a rectangular extrusion cap without stored
regions and rejects four source lines when two duplicate the same face edge.
No expected values in the assigned tests changed. No prohibited files edited.

Expected to flip (subject to CI and any independent failures):

- a_hole_to_an_earlier_cap_keeps_a_point_on_that_face
- a_plain_drilled_to_face_hole_keeps_its_shoulder_depth
- pointed_to_face_holes_still_require_a_proven_earlier_cap
- spatial_hole_arrays_refuse_unproven_entries_and_unsupported_placements
- a_through_all_hole_proves_a_whole_region_extrusion_cap

## Outstanding / boundaries

The 11 ordering cases are not claimed fixed. Their history count assertions can
pass while a fixed document index names an extrusion; neither moving assertions
to search by type nor changing the expected index proves the order correct.
The shared history Context/mod.rs is explicitly off limits, so any fix there
must be coordinated separately. The 9 region cases need the sketch lane's
projection work; this lane does not replace its representation in parallel.
The Inventor test needs native relation operands, and the taper fixture needs a
representable design-layer taper rather than erasing the refusal. These remain
unresolved, and this change does not claim all 28 failures are repaired.

## Validation

- cargo fmt --all: passed.
- git diff --check: passed.
- No builds or Rust tests run: the brief explicitly requires GitHub CI.
- CI must run the new whole_sketch_caps_need_no_stored_regions_but_need_every_edge
  unit test and the 28 assigned history tests. Passing status is not established.

## Second pass: region selection projection

Implemented in `dutchman-core/src/design_history/sketch.rs`: collect both outer
and inner boundary loops into the sketch's profile table, deduplicate them in
first-use order, and project explicit regions as `sketch_regions`. Each selected
whole region carries its own outer and hole indices. Interval-bearing uses retain
their interval and reversal in trimmed selections. Whole-sketch picks remain
whole-sketch picks. Added `selected_regions_keep_holes_and_consumer_identity`.

Expected additional flip: `selecting_nested_loops_leaves_the_inner_one_a_hole`.
The mixed whole/trimmed and touching/crossing region tests still need validation;
this patch does not claim those nine cases all pass.

### needs protected files

No protected files were edited. No precise protected-file change has been proven
for the ordering or pattern failures, so none is requested speculatively.

### Remaining acceptance work (not completed)

- Ordering: all 11 named ordering cases in `.lane/clusters.tsv` remain unproven.
  A fixed document index changing is insufficient evidence to change expectations.
- Regions: the two mixed-consumer cases, two touching cases, crossing case and
  three spline cases remain unproven. The recorded spline failure says Block is
  native ("the source states only its own kind"), which needs a separate adapter
  repair; retaining holes alone does not fix it.
- Constraints: `an_inventor_parts_hole_center_alignments_are_carried` remains
  unresolved. The mapper already recognizes circle_center_alignment, but the
  projection does not preserve that relation's native operands.
- Adapter: `holes_refuse_unproven_faces_and_unsupported_geometry` remains unproven.
  The current adapter already accepts taper_angle and projects it into bore.taper;
  the first-pass claim that it is not an accepted key is obsolete.
- Pattern: `later_patterns_can_select_a_whole_composite_mirror_result` remains
  unresolved and owned by this lane. No expectation was weakened.

The original cap-proof commit b1319738 is retained. No new commits were created:
the lane's standing rule prohibits writing git metadata and assigns commits to
the runner. Per-cluster commits and all-23 acceptance are therefore not claimed.
Failure bodies and first panic excerpts were extracted for all 28 tests into
`.lane/failure-bodies.txt` from the specified TSV and CI log. No Rust tests or
builds were run, as explicitly required by this brief. `cargo fmt --all` and
`git diff --check` passed. CI must run the added regression, the previous cap
regression, and all 28 assigned history tests.
