# Body fixture translation

Implemented a separate legacy_body.rs module with an additive legacy.rs hook.
Base fixtures emit Stored with a Base origin (including explicit empty lists).
Booleans emit typed target/tools, operation and tool disposition. Splits emit
ByTools selections and extension. Body moves/copies emit ordered transform steps
and copy counts; face translate/rotate/delete/replace and offsets use typed operands.
Projection now reads Stored, datum feature-result split tools, and ReplaceFaces.
No assertions or tests were removed or weakened.

## CI failures addressed by these translation paths

These are candidate fixes, not verified passing tests. The base tests use Stored;
Boolean tests use Combine; split tests use ByTools; body move/copy tests use
TransformBodies; face tests use MoveFaces, DeleteFaces, or Offset respectively.

- `a_base_feature_imports_its_own_body_when_the_source_keeps_it`
- `a_base_feature_is_imported_where_it_stands_in_the_timeline`
- `a_base_feature_proven_to_hold_no_bodies_builds_nothing`
- `a_body_split_by_a_datum_plane_keeps_each_piece_named`
- `a_body_split_by_a_flat_face_splits_along_its_plane`
- `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane`
- `a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane`
- `a_body_split_uses_the_signed_offset_datum_frame`
- `a_boolean_referencing_a_removed_tool_reports_a_history_blocker`
- `a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies`
- `a_face_moved_along_its_normal_becomes_an_offset_face_at_a_point_inside_it`
- `a_historical_face_is_deleted_by_a_point_inside_it`
- `a_later_face_end_can_select_the_first_half_of_a_split_extrude`
- `a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason`
- `a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason`
- `a_split_face_that_cannot_be_mapped_is_left_out_and_the_history_continues`
- `a_split_of_a_base_features_body_does_not_import_it_twice`
- `a_split_of_a_body_that_exists_only_earlier_imports_it_first`
- `a_split_places_a_body_moved_by_its_own_transform_before_naming_the_pieces`
- `a_split_reuses_a_base_import_selected_by_the_final_body_identity`
- `a_split_with_a_native_target_splits_the_body_it_consumed`
- `a_split_with_several_consumed_history_bodies_is_refused_by_name`
- `body_moves_keep_resolved_transforms_and_selected_bodies`
- `body_moves_rebuild_from_a_captured_base_with_two_identity_aliases`
- `body_moves_refuse_copies_unresolved_bodies_and_older_targets`
- `booleans_map_target_tools_operation_and_retention`
- `copying_body_moves_keep_the_source_and_name_the_copy`
- `generated_combine_tools_require_a_single_declared_producer_result`
- `later_body_mirrors_require_boolean_tools_to_be_retained`
- `offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input`
- `proved_consumed_boolean_tools_keep_names_only_on_044`
- `split_face_history_does_not_guess_projection_or_tool_extension`
- `split_face_history_does_not_use_final_faces_or_native_tools`
- `split_face_history_maps_a_datum_plane_and_preserves_volume`
- `split_face_history_maps_flat_tool_faces_to_their_plane`
- `split_face_history_refuses_old_targets_and_missing_input_geometry`
- `split_face_history_refuses_tool_faces_it_cannot_extend_to_one_plane`
- `split_face_history_refuses_unresolved_tool_faces_and_unextended_tools`
- `splitting_by_faces_of_the_final_model_is_refused_by_name`
- `unproved_consumed_boolean_tools_remain_blocked_on_every_target`

## Remaining work and validation

Incomplete: generated producer/local-id body selections, native selections with
resolved members, and conversion of legacy feature_input_topologies,
feature_result_topologies and history body snapshots into design evaluations.
Legacy outputs are still not reconstructed as design producer names. Consequently
some listed tests will still fail or reach an earlier refusal. Split project methods
other than intersection also remain unsupported by this adapter. This change does
not claim the complete family is repaired.

Checked the pinned cadmpeg-ir source at 2030033 and the supplied lane inventories.
Direct rustfmt completed successfully. Added a typed FeatureOperation round-trip
test covering stored empty bases, Boolean retention, body/face splits, copies,
face deletion, translation, and replacement. Cargo/buildq/tests were not run, per
the brief. GitHub CI must compile and run the new test and affected history tests.
