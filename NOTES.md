# Switch round 8: sw8-sketch

Grouped by `.lane/cluster.py`: 45 assigned tests. Counts are symptom groups, not claimed passing results. Read round 7 cluster table before source inspection. No test ran here.

| Count | Cluster |
|---:|---|
| 19 | Other assigned mapping/assertion failures (partly addressed; see second pass) |
| 4 | Fixture operation fell back to native (unresolved) |
| 2 | Planar relation adapter/projection gaps (unresolved) |
| 2 | Sketch carrier timeline ordering (unresolved) |
| 4 | Historical face profiles (blocked by excluded face-profile mapping) |
| 3 | Parameter binding (excluded Context owner) |
| 4 | Spatial adapter and projection gaps (unresolved) |
| 6 | Draft body selection (body lane dependency) |
| 1 | Explicit loft profile selection (implemented) |

## Implemented cause

The fixture adapter reduced `sketch_profiles: [0]` to a whole sketch in loft sections. The projection also collected region boundaries only from direct operation profiles and the loft normalizer accepted only whole sketches. Preserve explicit loft section boundaries as named sketch-region picks, collect their boundaries, and normalize them back to selected profile indices. Keep timeline checks and reject mixed sketches and regions with holes (not supported yet). Expected flip: `a_loft_between_sketch_profiles_becomes_a_solidcraft_loft`. Existing expectations are unchanged. Added a projection regression covering selected sections and a forward owner refusal.

## Remaining causes and limits

Parameter binding still needs Context::bound_parameter to consume the design bound_parameter property; Context is excluded. Historical profiles need the excluded face_profile path. Draft body selection belongs with the body lane. No excluded files edited.

The spatial adapter filter_map drops unrecognized native curves and relations lacking first/second operands; spatial profile frames are also not transferred. Its projection currently rejects several relation families. This needs a faithful design-layer representation rather than relaxing expectations. Planar relation fallback similarly replaces same_coordinate and solver-only relations with generic native rows, losing their structured operands and diagnostic reason. These are unresolved, not claimed fixes.

The supplied CI evidence is available; these failures require further implementation, not another CI run to diagnose. No assertions, golden bytes, or expected values were changed. These tests remain blocked/unresolved in this draft.

## Assigned tests by cluster

### Other assigned mapping/assertion failures (partly addressed; see second pass) (19)

- `one_sided_extrude_draft_keeps_its_sign_in_both_directions`: assertion `left == right` failed left: Null right: "-10 deg"
- `split_non_blind_extrudes_keep_one_source_outcome_and_each_draft`: assertion `left != right` failed left: Null right: Null
- `shape_ended_extrudes_refuse_multiple_target_faces`: history stopped at feature "Face extent": its extent pick does not resolve to one face (2 of 3 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off 
- `used_datum_helpers_keep_the_resolved_dependent_sketch_and_replay`: assertion failed: report.losses().iter().any(|loss| loss.detail.contains("its resolved placement is carried"))
- `a_sketch_and_extrude_history_is_written`: assertion `left == right` failed left: "{\n  \"appearances\": {\n    \"bodies\": {\n      \"unit cube\": {\n        \"color\": [\n          204,\n          51,\n          26\n        ],\n        \"name\": \"
- `face_extrudes_start_on_their_own_proven_profile_face`: assertion `left == right` failed left: 0 right: 1
- `scoped_extrudes_keep_older_target_bytes`: assertion `left == right` failed: 0.18.2 join left: [80, 75, 3, 4, 20, 0, 0, 0, 8, 0, 0, 0, 33, 0, 85, 29, 48, 220, 171, 14, 0, 0, 178, 37, 0, 0, 75, 0, 0, 0, 98, 108, 111, 98, 115, 47, 98, 102, 57, 100, 101
- `unresolved_revolve_does_not_take_extra_regions_needed_by_later_cuts_and_a_fillet`: assertion `left == right` failed: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [
- `unresolved_revolve_keeps_construction_and_reference_helpers`: assertion `left == right` failed: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [
- `feature_profiles_require_an_earlier_active_resolved_planar_sketch`: missing: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [
- `drafted_same_side_spans_keep_their_refusal_on_052`: assertion failed: history_line(&report).contains("draft on a symmetric or two-sided extrude") 
- `extrude_output_consumed_by_a_later_join_keeps_its_history_binding_and_replays`: assertion `left == right` failed left: Null right: Array [String("Produced A")]
- `one_sided_revolves_keep_selected_curves_and_a_sketch_axis`: assertion `left == right` failed left: String("line") right: "sketch_line"
- `a_revolve_about_a_line_of_its_sketch_keeps_that_line`: assertion `left == right` failed left: String("line") right: "sketch_line"
- `revolve_construction_options_map_or_name_the_face_maker`: 2 of 2 features rebuilt; unverified: verification turned off 
- `a_native_pick_of_the_one_region_gets_the_sketch_copy_without_its_dividers`: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_
- `directed_trimmed_revolves_select_the_interior_of_each_half_disc`: assertion `left == right` failed left: String("curves") right: "points"
- `an_inventor_shaped_extrude_needs_confirmation_for_several_profiles`: assertion `left == right` failed left: [("import", false), ("sketch", false)] right: [("sketch", false), ("extrude", false), ("import", true)]
- `path_patterns_use_mapped_sketch_curves_and_arc_length_spacing`: assertion failed: history_line(&report).starts_with("4 of 4 features rebuilt") 

### Fixture operation fell back to native (unresolved) (4)

- `unsupported_plane_and_vertex_extrude_ends_name_the_blocker`: flattened: feature "Block": the source states only its own kind 
- `an_offset_datum_with_independent_sketch_consumers_does_not_stop_history`: assertion `left == right` failed: flattened: feature "Offset datum": the source states only its own kind left: Blocked right: NotNeeded
- `a_sketchless_extrude_whose_body_a_later_fillet_changes_says_why_it_stops`: flattened: feature "Block": the source states only its own kind 
- `an_unresolved_sketch_is_a_named_loss_and_the_extrude_using_its_curves_still_maps`: assertion `left == right` failed: flattened: feature "Base sketch": the source states only its own kind left: Blocked right: Mapped

### Planar relation adapter/projection gaps (unresolved) (2)

- `additional_sketch_relations_keep_their_intent_and_cube_volume`: {"kind":"same_coordinate","relation":{"axis":"u","first":{"kind":"start","value":"f3d:model:sketch-entity#1"},"second":{"kind":"end","value":"f3d:model:sketch-entity#3"}}}: [Loss { severity: Info, subject: "step/
- `solver_only_sketch_relations_are_counted_without_flattening`: assertion failed: loss.detail.contains("solver scalar identities have no sketch entity binding") 

### Sketch carrier timeline ordering (unresolved) (2)

- `partial_history_keeps_a_sketch_without_a_timeline_row`: assertion `left == right` failed left: History right: PartialHistory
- `a_blocker_keeps_the_prefix_and_later_resolved_sketches`: assertion `left == right` failed left: [("sketch", false), ("sketch", false), ("extrude", true), ("import", false)] right: [("sketch", false), ("extrude", true), ("sketch", false), ("import", false)]

### Historical face profiles (blocked by excluded face-profile mapping) (4)

- `a_face_extrude_reapplied_to_a_base_body_stored_as_the_design_ends_is_refused`: flattened: feature "Face extrude": historical profiles are not mapped yet 
- `a_revolve_of_a_historical_face_waits_for_the_replay_that_proves_the_face`: flattened: feature "Face extrude": historical profiles are not mapped yet 
- `a_one_sided_partial_revolve_of_a_face_across_its_axis_is_refused`: flattened: feature "Face extrude": historical profiles are not mapped yet 
- `a_historical_face_extrude_without_a_replay_waits_for_one`: flattened: feature "Face extrude": historical profiles are not mapped yet 

### Parameter binding (excluded Context owner) (3)

- `an_extrude_distance_follows_the_parameter_that_sets_it`: assertion `left == right` failed left: "10 mm" right: "d1"
- `an_inventor_extrude_distance_keeps_its_expression_and_follows_the_user_parameter`: assertion `left == right` failed left: String("10 mm") right: "d1"
- `a_partial_revolve_angle_follows_the_parameter_that_sets_it`: 90 deg 

### Spatial adapter and projection gaps (unresolved) (4)

- `spatial_044_older_targets_keep_the_legacy_sketch_bytes`: assertion failed: report.losses().iter().any(|l| l.detail.starts_with("4 constraints not carried:"))
- `spatial_044_extrudes_require_a_planar_loop_and_source_proof`: Sketch Rail sketch: Empty sketch placeholder: cadmpeg supplied no drawable sketch geometry; the decoded model does not identify whether this sketch was empty in the source or its curves were not read yet; flatten
- `circles_points_and_unmappable_geometry_in_a_spatial_sketch_are_reported`: assertion `left == right` failed: [Object {"fit": Array [Array [Number(0.0), Number(0.0), Number(0.0)], Array [Number(0.0), Number(0.0), Number(30.0)]], "id": String("w1"), "pts": Array [Array [Number(0.0), Numbe
- `a_sweep_along_a_curve_a_spatial_sketch_could_not_carry_stops_the_history_there`: Sketch Rail sketch: Empty sketch placeholder: cadmpeg supplied no drawable sketch geometry; the decoded model does not identify whether this sketch was empty in the source or its curves were not read yet; flatten

### Draft body selection (body lane dependency) (6)

- `a_fixed_plane_draft_pulls_along_its_neutral_faces_outward_normal`: history stopped at feature "Draft1": it selects no bodies (2 of 3 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off 
- `a_flipped_draft_pulls_against_its_neutral_face_and_writes_the_angles_size`: history stopped at feature "Draft1": it selects no bodies (2 of 3 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off 
- `drafts_that_are_not_mapped_yet_are_refused_by_name`: its neutral face's side is not stated by its input topology: history stopped at feature "Draft1": it selects no bodies (2 of 3 features rebuilt); the rest is the imported final shape; prefix unverified: verificat
- `drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason`: history stopped at feature "Draft1": it selects no bodies (2 of 3 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off 
- `drafts_require_selected_faces_on_the_target_body`: assertion `left == right` failed: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [
- `cylindrical_drafts_select_the_wall_and_write_both_taper_directions`: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_

### Explicit loft profile selection (implemented) (1)

- `a_loft_between_sketch_profiles_becomes_a_solidcraft_loft`: assertion `left == right` failed left: String("all") right: "curves"

## Validation

- `cargo fmt --all` and `cargo fmt --all --check`: passed.
- `python3 scripts/changelog.py check`: passed after correcting fragment heading.
- `python3 scripts/check-test-accept.py`: passed.
- `git diff --check`: passed.
- Rust tests and Clippy: not run; this brief requires GitHub CI and forbids local cargo except fmt.
- Full acceptance remains blocked on the unresolved clusters above; this draft contains the completed loft fix, not a claim that all 45 pass.

## Second pass changes

The first commit is retained. This pass leaves changes unstaged for the lane runner;
no commits or pushes were attempted because the standing lane rule forbids git metadata writes.
The requested per-cluster commits therefore cannot be created here.

### Expected flips (not executed)

- `one_sided_revolves_keep_selected_curves_and_a_sketch_axis`
- `a_revolve_about_a_line_of_its_sketch_keeps_that_line`

Cause: the synthetic adapter replaced the axis with resolved coordinates, and the
projection emitted only those coordinates. Preserve its selected entities as a
coincident construction input; reconstruct the sketch-curves reference after the
ordinary carrier availability proof. Retain that carrier dependency as well.
Added an adapter regression that deserializes the resulting typed feature.

- `shape_ended_extrudes_refuse_multiple_target_faces`

Cause: the adapter correctly groups identities sharing a producer, but the extent
projection required one resolved identity per pick. Preserve all bounded, distinct
face identities so the existing to-shape mapper supplies its multiple-face refusal.
This does not accept the unsupported extrusion. Extended the projection regression
with grouped identities and duplicate refusal. The pre-switch mapper already
owned the operation-specific refusal.

### Draft body selection (implemented; six candidate flips)

All six tests in the draft group above should proceed beyond the missing-output
body-selection failure. The pre-switch draft mapper also read feature outputs;
the switch stopped reliably supplying those identities. When outputs are absent,
use the selected faces' input-state ownership, prove unique membership, resolve
that body through the existing body/slot binding, and retain the existing
single-body and selected-face checks. Explicit output selections keep their path.
The final results of all six tests remain unverified.

## needs protected files

- `a_face_extrude_reapplied_to_a_base_body_stored_as_the_design_ends_is_refused`:
  face_profile.rs must accept the projected historical selection and prove input
  state membership, then retain the existing refusal against reapplying a feature
  to a body already containing its result.
- `a_revolve_of_a_historical_face_waits_for_the_replay_that_proves_the_face`:
  face_profile.rs and history Context must retain the input face's replay proof;
  a cached final face alone must not authorize the revolve.
- `a_one_sided_partial_revolve_of_a_face_across_its_axis_is_refused`:
  face_profile.rs must expose the historical face boundary to the existing
  one-sided revolve axis-crossing proof, without treating it as a whole sketch.
- `a_historical_face_extrude_without_a_replay_waits_for_one`:
  face_profile.rs must distinguish a captured input face from a replay-proven
  face and retain the named refusal when replay is absent.
- `an_extrude_distance_follows_the_parameter_that_sets_it`:
  Context::bound_parameter must consume the projected bound_parameter metadata
  rather than substituting the evaluated 10 mm scalar.
- `an_inventor_extrude_distance_keeps_its_expression_and_follows_the_user_parameter`:
  the same binding must resolve the Inventor expression parameter to d1 and keep
  its user-parameter dependency; retaining only the evaluated scalar loses edits.
- `a_partial_revolve_angle_follows_the_parameter_that_sets_it`:
  Context must bind angular operands to their projected parameter identity and
  retain unit conversion instead of emitting a fixed 90 deg literal.

## Second pass outstanding implementation

This is not full acceptance. Native fallback (4), planar relations (2), carrier
ordering (2), spatial gaps (4), and the other 16 entries in the original Other
group remain unresolved. Extrude-side draft angles are still discarded; the
second-pass change does not fix that finding. The original loft fix remains.
No expectations or golden files were changed. Evidence extraction for all 45
assigned tests is in ignored `.lane/evidence.txt` (test bodies and matching CI
assertion excerpts); it is not a claim that every code path has been repaired.

Second-pass checks: `cargo fmt --all --check`, `git diff --check`,
`python3 scripts/changelog.py check`, and `python3 scripts/check-test-accept.py`
passed. No Rust compilation, tests, or Clippy ran, as required by this brief.
CI still needs to run both changed crates' tests, including the history tests
listed above and the new typed-axis/grouped-face regressions.
