# Switch round 8: sw8-body

Grouping: `.lane/cluster.py`, applied to the assigned TSV (56 tests).
Counts group first panic symptoms and test families, not measured post-change failures.

| Count | Cluster |
|---:|---|
| 10 | Stored/base snapshots and ordering |
| 4 | Sheet operations (design representation gap) |
| 8 | Body output naming and seed availability |
| 13 | Split body/face input evidence and datum lookup |
| 4 | Blend selection (owned by another lane) |
| 8 | Other replay/order/proof failures |
| 9 | Historical face input states |

## Stored/base snapshots and ordering

- `a_base_feature_proven_to_hold_no_bodies_builds_nothing`
- `a_base_feature_holding_every_body_writes_no_second_copy`
- `an_empty_base_region_does_not_consume_an_import_name`
- `an_omitted_base_region_does_not_discard_history_or_shift_body_colours`
- `stored_geometry_alone_becomes_an_import_without_lost_history`
- `stored_geometry_without_bodies_is_refused_specifically`
- `stored_geometry_keeps_the_features_after_it`
- `a_base_feature_is_imported_where_it_stands_in_the_timeline`
- `pasted_copies_are_imported_where_the_paste_stands_in_the_timeline`
- `a_missing_recipe_uses_final_geometry_only_without_later_body_changes`

## Sheet operations (design representation gap)

- `edge_flanges_refuse_bases_without_a_proven_rectangular_body`
- `a_plate_starting_at_the_outer_face_is_the_same_edge_flange`
- `attached_plates_use_the_actual_concave_base_edge_on_either_face_and_winding`
- `a_corner_that_leaves_its_body_unchanged_needs_no_feature`

## Body output naming and seed availability

- `body_mirrors_select_named_bodies_and_keep_the_plane`
- `a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies`
- `later_body_mirrors_require_boolean_tools_to_be_retained`
- `body_moves_keep_resolved_transforms_and_selected_bodies`
- `copying_body_moves_keep_the_source_and_name_the_copy`
- `body_moves_refuse_copies_unresolved_bodies_and_older_targets`
- `body_patterns_use_names_assigned_by_earlier_features`
- `body_patterns_resolve_generated_and_input_state_seeds`

## Split body/face input evidence and datum lookup

- `a_split_of_a_body_that_exists_only_earlier_imports_it_first`
- `a_body_split_by_a_flat_face_splits_along_its_plane`
- `a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane`
- `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane`
- `new_split_paths_flatten_with_a_named_reason_below_the_release_window`
- `a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason`
- `a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason`
- `split_pieces_that_cannot_be_told_apart_are_not_selected_later`
- `splitting_by_faces_of_the_final_model_is_refused_by_name`
- `a_body_split_uses_the_signed_offset_datum_frame`
- `split_face_history_maps_a_datum_plane_and_preserves_volume`
- `split_face_history_does_not_use_final_faces_or_native_tools`
- `a_split_face_that_cannot_be_mapped_is_left_out_and_the_history_continues`

## Blend selection (owned by another lane)

- `blends_refuse_unsupported_dimensions_and_unordered_reference_faces`
- `unequal_chamfers_need_their_face_on_the_source_body_and_in_solidcraft`
- `blends_on_a_full_circle_need_the_circle_its_faces_and_the_source_cut`
- `a_distance_angle_chamfer_requires_perpendicular_input_faces`

## Other replay/order/proof failures

- `an_unused_joint_origin_does_not_stop_later_body_history`
- `through_all_cuts_require_a_body_before_the_cut_in_ordinal_order`
- `an_inferred_native_profile_is_kept_only_when_the_body_check_confirms_it`
- `candidates_that_measure_alike_are_a_tie_unless_one_alone_has_the_source_faces`
- `a_join_that_merges_no_body_targets_its_output_body`
- `a_retained_prefix_with_a_measured_source_state_difference_uses_the_final_import`
- `checkpoint_backoff_stops_at_an_unmeasured_checkpoint_but_allows_an_extra_body`
- `countersink_to_face_with_a_drill_point_keeps_later_history`

## Historical face input states

- `a_face_moved_along_its_normal_becomes_an_offset_face_at_a_point_inside_it`
- `offset_face_body_binding_preserves_older_targets`
- `offset_faces_refuse_input_topology_without_unique_body_ownership`
- `offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input`
- `offset_faces_refuse_faces_of_several_bodies_or_without_an_owner`
- `a_historical_face_without_edge_geometry_is_refused_for_that_reason`
- `a_loft_section_that_is_a_historical_face_waits_for_the_replay_that_proves_it`
- `a_loft_section_of_several_faces_is_refused`
- `shells_map_historical_input_faces_and_signed_direction`

## Causes and changes

- `legacy::from_value` qualified the fixture's `feature_input_topologies` but never called
  `legacy_states::translate`. Now it translates them after output snapshots, so an explicit
  input state replaces a generated snapshot at the same position. Expected to unblock the
  historical face cluster (9) and historical split inputs within the split cluster (13),
  including offset ownership refusals, shell mapping, and coplanar splitting-face checks.
  These are predictions awaiting CI, not claims that every assertion now passes.
- `legacy_outputs::translate` kept its own previously generated evaluations after fixture
  edits. It now rebuilds only evaluations with its reserved `test:legacy-output-` prefix;
  explicitly captured evaluations remain authoritative. This is relevant to body naming (8),
  checkpoint/replay fixtures and edited split bodies. No production inference is added.
- Base-feature bodies are explicit operands, not necessarily outputs. The adapter now stores
  that operand list, including a proven empty list. Expected to help the empty-base tests and
  stored/base snapshot cluster (10). Stored-geometry ordering may still fail independently.

## Remaining limitations / ownership

- Split datum lookup still requires the referenced feature in `Plan.features`; the assigned
  missing-datum cases need follow-up if CI still fails. No expectation changed.
- Sheet plate/corner representation remains a design-layer gap described by round 7's map.
  The four assigned sheet cases are blocked on that representation/product decision.
- Four blend cases require the explicitly excluded blend/edge selection modules. No edits there.
- Historical loft/profile cases may still need the excluded `face_profile.rs`; input state
  restoration alone does not implement historical profile projection.
- The eight miscellaneous proof/order cases and remaining pattern seed/retained-tool cases
  need CI to distinguish the shared adapter fixes from additional mapper causes. No test was
  weakened and no expected value changed.

## Validation

- `cargo fmt --all`: passed.
- Runtime tests not run: this brief prohibits cargo other than fmt on fleet and specifies GitHub
  CI. CI should run the 56 assigned history tests and the new legacy_outputs regression tests.
- Regression tests cover snapshot refresh, captured-state preservation and explicit empty base
  operands; existing legacy_states tests cover positional input-state translation.
