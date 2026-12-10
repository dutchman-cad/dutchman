# Sheet / Modify / Draft switch follow-up

Baseline: 631d4587, cadmpeg 20300339a8. Changes remain unstaged. This is a
partial repair, not a claim that the 16 history tests pass.

## Trace and changes

`input_edge_flange` -> legacy_sweeps::operation -> typed sheet_metal/flange ->
sheet::flange previously supplied fabricated native edge picks. The adapter now
uses feature-result picks with resolved edge identities. The projector accepts
exactly one edge per pick and still requires membership in the consumer's input
state. Missing input geometry retains the writer's expected named reason.

`cube_draft` -> legacy_dress_up::operation -> dress_up::project lost independent
pulls and symmetric sides. Both now survive as typed construction/angle operands.
Explicit independent pulls are refused even when parallel to the neutral normal.
The adapter stores the angle's size, preserving the fixture's already-stated flip.
Resolved face picks now reach strict input-membership checks.

`body_move` -> legacy_body::operation -> body::project(transform_bodies) already
encodes moves/copies and resolved body identities. Native body operands formerly
fell back to an uninformative native operation; they now reach an explicit native
body-reference refusal. Historical body selections also retain bodies, not faces.

Minimal shared changes: legacy_body::selection is also used for other body edits;
body::named now names the native-body refusal. dress_up::selection_ids is shared
with shell/offset and accepts resolved feature-result identities with the same
membership, uniqueness, and option checks. Missing shell/draft state names the
required input topology. No version gate or golden expectation changed.

## Per-test audit

All results below are reasoning from source; CI must execute every case.

| Test | Change or remaining work |
| --- | --- |
| body_moves_keep_resolved_transforms_and_selected_bodies | Existing typed move path audited; resolved body picks already present on this head. Needs CI. |
| copying_body_moves_keep_the_source_and_name_the_copy | Same typed transform/copy path; output naming remains in writer. Needs CI. |
| body_moves_refuse_copies_unresolved_bodies_and_older_targets | Native selection now stays typed and reaches named refusal; copy-count and version gates retained. |
| unsupported_modify_options_explain_what_stops_history | Shell/draft missing-state reasons and native combine selections repaired. Remaining: mirror_shape has no adapter; unresolved thread variants also need typed encoding. Not fully fixed. |
| edge_flanges_pick_their_own_input_edges_and_keep_dimensions | Resolved edge adapter + projector support. Existing dimensions and historical membership retained. |
| edge_flanges_refuse_bases_without_a_proven_rectangular_body | Same resolved edge path now reaches existing writer base proof. Needs CI for every variant. |
| edge_flanges_refuse_final_body_edge_selections | Missing input state now names required input edge geometry; no final-body fallback. |
| hems_explain_the_form_or_dimension_that_cannot_be_expressed | Remaining: no legacy hem adapter; still becomes native before hem_refusal. |
| an_attached_plate_and_its_bend_become_one_edge_flange | Remaining: attached-plate adapter absent; typed wall/flange does not retain the old attachment/plate/bend correspondence. |
| a_plate_attached_along_two_edges_is_one_flange_on_both | Same outstanding attached-plate encoding and pair projection. |
| a_plate_starting_at_the_outer_face_is_the_same_edge_flange | Same outstanding attached-plate encoding and pair projection. |
| an_attached_plate_that_is_not_a_plain_edge_flange_is_refused | Same outstanding encoding; rectangle/start-position refusals cannot be reached after operands become native. |
| a_fixed_plane_draft_pulls_along_its_neutral_faces_outward_normal | Resolved face picks now accepted with strict input membership; existing perpendicular neutral-plane construction retained. |
| a_flipped_draft_pulls_against_its_neutral_face_and_writes_the_angles_size | Same selection fix, plus angle size preserves explicitly stated outward flip for negative source angles. |
| drafts_that_are_not_mapped_yet_are_refused_by_name | Independent pull and symmetric side preserved and refused by name; resolved neutral membership and ambiguity checks retained. |
| drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason | Resolved draft selection now reaches unchanged 0.46.1 writer gate. |

## Validation

Passed: cargo fmt --all; git diff --check; changelog check (see lane result).
No Rust builds/tests or buildq jobs started, as requested. Added core unit tests
for native body refusal, resolved flange membership/type checks, resolved draft
membership and independently stated pulls. Added adapter deserialization coverage
for draft flip/refusal operands. CI must compile and run these and the supplied
history cases. Attached plate, hem, and the remaining Modify variants above are
implementation gaps, not machine/test blockers.
