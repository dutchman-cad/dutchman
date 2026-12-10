# Face-extrude lane notes

Worktree: switch-face-extrude, starting at 631d4587. The generic lane preamble
names switch-asserts-other, but the task-specific worktree and the writable
workspace are switch-face-extrude; all edits stay here.

The supplied failure log is from 3eb0ee46. The starting branch already contains
d876e329, which adds historical face profiles to the synthetic adapter and
resolved face operands to the projector. Thus these are not fourteen independent
missing production feature kinds: Face extrude is the fixture feature's name,
even when its definition is replaced by move/delete/loft/shell/split operations.

Change in this lane: swept_profile also accepts the projector's `historical`
spelling, in addition to the initial fixture's `historical_faces`. Without this,
editing projected feature rows can downgrade an extrusion to native on the next
adapter pass. This is a minimal shared helper change for face profiles only;
revolve uses the same helper. No production code or refusal expectations change.
The new history regression forces two edits for both cube faces and checks the
extrude kind, selected face identity and input topology survive.

## Per-test audit

Results below are source reasoning, not execution results.

- `a_face_extrude_reapplied_to_a_base_body_stored_as_the_design_ends_is_refused`: Inherited face-profile encoding plus this historical alias preserve the extrude when the base feature is edited. Keep the refusal for reapplying to an end-state base body.
- `a_face_moved_along_its_normal_becomes_an_offset_face_at_a_point_inside_it`: Inherited body adapter encodes move_face/offset and resolved input faces. This replaces the old native fallback; point selection still needs CI verification.
- `a_historical_face_extrude_without_a_replay_waits_for_one`: Inherited swept_profile encoding reaches the replay guard. Keep the replay-required refusal.
- `a_historical_face_is_deleted_by_a_point_inside_it`: Inherited delete_faces and resolved historical face encoding replace the old native fallback. Check interior-point selection and heal modes in CI.
- `a_loft_section_of_several_faces_is_refused`: Uses face_loft after face_extrude. The inherited profile fix removes the original native blocker; several-face refusal remains required. Loft encoding is separate from the historical alias changed here.
- `a_loft_section_that_is_a_historical_face_waits_for_the_replay_that_proves_it`: Uses face_loft after face_extrude. The inherited profile fix removes the original native blocker; replay-required refusal remains required. Loft encoding still needs CI verification.
- `a_native_face_deletion_is_refused_for_its_selection`: Original Face extrude blocker is removed by the inherited fix. Remaining known gap: legacy_body::selection does not encode native face selections, so delete_face can still fall back to native instead of its selection-specific refusal. No refusal expectation was weakened.
- `a_one_sided_partial_revolve_of_a_face_across_its_axis_is_refused`: Inherited swept_profile supports the historical face revolve. Preserve the one-side-of-oriented-axis refusal.
- `a_revolve_of_a_historical_face_waits_for_the_replay_that_proves_the_face`: Inherited swept_profile supports the historical face revolve. Preserve the replay-required refusal.
- `offset_face_body_binding_preserves_older_targets`: Inherited offset adapter reaches version-gated body binding. Keep all older target expectations; verify in CI.
- `rotated_and_slid_faces_are_refused_for_their_motion`: Inherited move_faces adapter retains rotate/translate motion. Preserve motion-specific refusals.
- `shells_map_historical_input_faces_and_signed_direction`: Inherited dress-up adapter retains historical removed faces. Verify signed shell direction and input face mapping in CI.
- `split_face_history_maps_a_datum_plane_and_preserves_volume`: Inherited split adapter retains historical targets and datum tool. Verify plane, body binding and volume in CI.
- `transform_faces_require_a_replay_proof`: Inherited move_faces adapter retains rotation/translation. Preserve motion refusals and replay behavior.

## Validation

- `cargo fmt --all`: passed.
- `git diff --check`: passed.
- No builds or tests run, as explicitly required by this brief.
- CI must run all fourteen listed history tests and
  `historical_face_extrude_profiles_survive_fixture_edits`.
- The native deletion selection gap above is still outstanding; this is not a
  claim that all fourteen tests pass. The inherited loft path also needs CI
  confirmation independently of this alias fix.
