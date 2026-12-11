# Assigned Windows failures

Input: `sw3-rest-a.tsv`, CI on 6c88ba19; 162 assigned tests. No tests were run on this machine, as required. Counts below describe the original failures, not confirmed passes.

## Groups

| Original cause / symptom | Count |
| --- | ---: |
| Expectation mismatch (inspect per-test evidence) | 68 |
| Missing projected output (Option) | 28 |
| Other reported refusal or report difference | 27 |
| Design schema / identity mismatch | 10 |
| Body or seed naming | 9 |
| Missing projected output (index) | 6 |
| Sketch history ownership | 3 |
| Missing split input state or datum | 3 |
| Duplicate timeline membership | 3 |
| Native fallback in feature projection | 3 |
| Direction schema validation | 2 |

## Changes

Shared helper changed: `crates/dutchman-solidcraft/tests/common/legacy.rs` only.

- Preserve each unchanged design feature independently when another feature changes. Previously a sibling edit sent all features through the partial legacy encoder, losing typed operands and producing native fallbacks. This addresses the adapter's lossy re-encoding path; its effect on the assigned failures requires CI.
- Rebuild sketch ownership when feature rows change, even if the sketch arena is unchanged. Keeping old sketch records could retain an owner removed from the timeline.
- Match referenced identities exactly rather than searching serialized JSON substrings, so sketch #1 does not accidentally match sketch #10.
- Add regressions for sibling preservation and exact sketch identity matching. No existing expectations changed; negative tests retain their original refusal assertions. Production conversion behavior is unchanged: these changes affect synthetic test adaptation only.

## Validation and remaining work

`cargo fmt --all --check` and `git diff --check` passed after formatting. No build, test, generator, or buildq job was run. The new regressions and all 162 assigned tests still require CI. These changes do not establish that all assigned failures are fixed. Direct design-history schema failures, missing evaluated states, unsupported operation encoders, and remaining expectation differences still need diagnosis and implementation. There is no external blocker; this is unfinished work.

The following inventory retains every assigned row for follow-up. Status for every row is **unverified / still failing until rerun**, including rows potentially addressed by the shared changes above.

| File | Test | Original group |
| --- | --- | --- |
| history.rs:9467 | `a_base_feature_is_imported_where_it_stands_in_the_timeline` | Sketch history ownership |
| history.rs:10277 | `a_base_flange_becomes_a_solidcraft_sheet_under_a_rule_of_its_thickness` | Other reported refusal or report difference |
| history.rs:18863 | `a_blocker_keeps_the_prefix_and_later_resolved_sketches` | Expectation mismatch (inspect per-test evidence) |
| history.rs:14637 | `a_body_split_by_a_datum_plane_keeps_each_piece_named` | Missing projected output (Option) |
| history.rs:15100 | `a_body_split_by_a_flat_face_splits_along_its_plane` | Missing split input state or datum |
| history.rs:15149 | `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane` | Duplicate timeline membership |
| history.rs:15149 | `a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane` | Duplicate timeline membership |
| history.rs:21219 | `a_body_split_uses_the_signed_offset_datum_frame` | Direction schema validation |
| history.rs:21915 | `a_body_the_source_hides_stays_hidden_when_the_history_rebuilds_it` | Expectation mismatch (inspect per-test evidence) |
| history.rs:21359 | `a_body_the_source_leaves_unnamed_gets_a_name_later_features_can_target` | Expectation mismatch (inspect per-test evidence) |
| history.rs:15441 | `a_boolean_referencing_a_removed_tool_reports_a_history_blocker` | Expectation mismatch (inspect per-test evidence) |
| history.rs:15413 | `a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies` | Body or seed naming |
| history.rs:8512 | `a_circle_keeps_its_closed_periodic_spline_hole` | Expectation mismatch (inspect per-test evidence) |
| history.rs:8538 | `a_clamped_nonperiodic_closed_spline_also_bounds_a_hole` | Expectation mismatch (inspect per-test evidence) |
| history.rs:26347 | `a_complete_replay_difference_checks_checkpoints_before_discarding_the_prefix` | Expectation mismatch (inspect per-test evidence) |
| history.rs:11489 | `a_corner_that_leaves_its_body_unchanged_needs_no_feature` | Expectation mismatch (inspect per-test evidence) |
| history.rs:5687 | `a_curve_another_feature_names_stays_real_geometry` | Missing projected output (Option) |
| history.rs:22441 | `a_design_extent_the_design_leaves_unstated_is_refused_not_guessed` | Other reported refusal or report difference |
| history.rs:11604 | `a_design_of_parameters_alone_is_written_with_its_parameters` | Other reported refusal or report difference |
| history.rs:5028 | `a_drilled_form_keeps_its_included_angle_and_shoulder_depth` | Expectation mismatch (inspect per-test evidence) |
| history.rs:8160 | `a_face_colour_becomes_a_face_look_on_that_face` | Missing projected output (Option) |
| history.rs:13806 | `a_face_end_does_not_silently_reverse_the_extrude` | Expectation mismatch (inspect per-test evidence) |
| history.rs:8039 | `a_feature_pattern_names_its_seed` | Body or seed naming |
| history.rs:17901 | `a_fillet_remains_mapped_when_standing_up` | Other reported refusal or report difference |
| history.rs:5008 | `a_hole_can_select_sketch_points_or_circle_centres` | Expectation mismatch (inspect per-test evidence) |
| history.rs:28526 | `a_hole_pointing_out_of_the_part_keeps_its_direction_in_the_design` | Expectation mismatch (inspect per-test evidence) |
| history.rs:6241 | `a_hole_touching_its_square_from_inside_is_named_by_a_point_between_them` | Other reported refusal or report difference |
| history.rs:6269 | `a_hole_touching_its_square_keeps_the_refusal_before_solidcraft_054` | Other reported refusal or report difference |
| history.rs:21694 | `a_host_evaluator_proves_a_blend_and_verifies_the_fixture` | Expectation mismatch (inspect per-test evidence) |
| history.rs:21746 | `a_host_evaluator_reports_geometry_warnings_after_replacing_a_differing_replay` | Expectation mismatch (inspect per-test evidence) |
| history.rs:21400 | `a_join_before_any_body_makes_and_names_the_first_body` | Expectation mismatch (inspect per-test evidence) |
| history.rs:23621 | `a_join_that_merges_no_body_targets_its_output_body` | Expectation mismatch (inspect per-test evidence) |
| history.rs:1561 | `a_loft_along_a_guide_rail_keeps_its_rail` | Missing projected output (Option) |
| history.rs:985 | `a_loft_between_sketch_profiles_becomes_a_solidcraft_loft` | Expectation mismatch (inspect per-test evidence) |
| history.rs:1279 | `a_loft_section_taking_several_loops_of_its_sketch_is_refused` | Missing projected output (Option) |
| history.rs:6428 | `a_loop_no_feature_takes_is_written_as_construction` | Other reported refusal or report difference |
| history.rs:20976 | `a_loose_corner_is_held_so_a_parameter_edit_moves_only_what_it_drives` | Expectation mismatch (inspect per-test evidence) |
| history.rs:26797 | `a_mirror_of_a_draft_is_refused_by_name` | Expectation mismatch (inspect per-test evidence) |
| history.rs:8721 | `a_mirror_of_features_becomes_a_solidcraft_mirror` | Body or seed naming |
| history.rs:9695 | `a_missing_recipe_uses_final_geometry_only_without_later_body_changes` | Expectation mismatch (inspect per-test evidence) |
| history.rs:2076 | `a_native_feature_named_as_built_still_stops_history` | Expectation mismatch (inspect per-test evidence) |
| history.rs:5829 | `a_native_pick_of_the_one_region_gets_the_sketch_copy_without_its_dividers` | Other reported refusal or report difference |
| history.rs:20493 | `a_native_symmetric_extrude_keeps_its_literal_distance` | Missing projected output (index) |
| history.rs:10132 | `a_nonplanar_attachment_keeps_reference_curves_and_independent_features` | Missing projected output (Option) |
| history.rs:20911 | `a_partial_revolve_angle_follows_the_parameter_that_sets_it` | Other reported refusal or report difference |
| history.rs:4060 | `a_plain_drilled_form_keeps_its_angle_and_shoulder_depth` | Expectation mismatch (inspect per-test evidence) |
| helpers.rs:204 | `a_point_used_by_a_resolved_coordinate_system_keeps_history` | Expectation mismatch (inspect per-test evidence) |
| history.rs:25726 | `a_prefix_inside_the_source_shape_is_not_kept_when_only_a_blend_follows` | Expectation mismatch (inspect per-test evidence) |
| history.rs:23143 | `a_profile_region_is_inferred_when_only_one_candidate_measures_as_the_source` | Expectation mismatch (inspect per-test evidence) |
| history.rs:6535 | `a_region_whose_holes_cross_is_named_by_a_point` | Expectation mismatch (inspect per-test evidence) |
| history.rs:2593 | `a_retained_prefix_with_a_measured_source_state_difference_uses_the_final_import` | Expectation mismatch (inspect per-test evidence) |
| history.rs:3484 | `a_revolve_about_a_line_of_its_sketch_keeps_that_line` | Expectation mismatch (inspect per-test evidence) |
| history.rs:5615 | `a_selected_crossed_loop_maps_to_its_atomic_regions` | Expectation mismatch (inspect per-test evidence) |
| history.rs:3745 | `a_simple_hole_at_a_sketch_circle_becomes_a_solidcraft_hole` | Expectation mismatch (inspect per-test evidence) |
| history.rs:1900 | `a_sketch_and_extrude_history_is_written` | Expectation mismatch (inspect per-test evidence) |
| history.rs:9915 | `a_sketch_with_no_timeline_row_is_written_before_the_extrude_that_uses_it` | Expectation mismatch (inspect per-test evidence) |
| history.rs:15267 | `a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason` | Missing split input state or datum |
| history.rs:15149 | `a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason` | Duplicate timeline membership |
| history.rs:27497 | `a_split_face_that_cannot_be_mapped_is_left_out_and_the_history_continues` | Missing projected output (Option) |
| history.rs:14798 | `a_split_of_a_body_that_exists_only_earlier_imports_it_first` | Missing split input state or datum |
| history.rs:14706 | `a_split_places_a_body_moved_by_its_own_transform_before_naming_the_pieces` | Missing projected output (Option) |
| history.rs:15006 | `a_split_with_several_consumed_history_bodies_is_refused_by_name` | Missing projected output (Option) |
| history.rs:478 | `a_sweep_along_a_curve_a_spatial_sketch_could_not_carry_stops_the_history_there` | Other reported refusal or report difference |
| history.rs:272 | `a_sweep_along_sketch_curves_becomes_a_solidcraft_sweep` | Expectation mismatch (inspect per-test evidence) |
| history.rs:10006 | `a_sweep_along_the_3d_curves_of_an_unresolved_sketch_still_maps` | Missing projected output (Option) |
| history.rs:713 | `a_sweep_guide_rail_keeps_its_sketch_and_curve_selection` | Missing projected output (Option) |
| history.rs:494 | `a_sweep_selecting_spatial_curves_by_native_records_is_a_precise_reason` | Other reported refusal or report difference |
| history.rs:2122 | `a_symmetric_through_all_extent_is_mapped` | Expectation mismatch (inspect per-test evidence) |
| history.rs:13783 | `a_two_sided_extrude_can_end_at_a_face_along_the_positive_normal` | Expectation mismatch (inspect per-test evidence) |
| history.rs:1491 | `a_whole_sketch_loft_rail_is_its_one_curve` | Missing projected output (Option) |
| history.rs:13957 | `additional_sketch_relations_keep_their_intent_and_cube_volume` | Other reported refusal or report difference |
| history.rs:23317 | `an_annulus_disc_and_remote_region_cannot_claim_uniqueness_from_shared_centroids` | Native fallback in feature projection |
| history.rs:21113 | `an_empty_base_region_does_not_consume_an_import_name` | Sketch history ownership |
| history.rs:20493 | `an_extrude_distance_follows_the_parameter_that_sets_it` | Missing projected output (index) |
| history.rs:20493 | `an_extrude_distance_keeps_its_value_when_no_single_parameter_matches` | Missing projected output (index) |
| history.rs:21544 | `an_extrude_whose_region_differs_from_the_source_end_cap_is_blocked` | Missing projected output (Option) |
| history.rs:21544 | `an_extrude_with_no_end_cap_in_the_model_is_kept_but_its_profile_is_unproven` | Missing projected output (Option) |
| history.rs:23380 | `an_incomplete_alternative_cannot_make_a_matching_region_look_unique` | Native fallback in feature projection |
| history.rs:21778 | `an_inferred_native_profile_is_kept_only_when_the_body_check_confirms_it` | Expectation mismatch (inspect per-test evidence) |
| history.rs:21817 | `an_inferred_native_profile_is_refused_without_a_matching_body_check` | Expectation mismatch (inspect per-test evidence) |
| history.rs:21871 | `an_inferred_partial_profile_needs_known_bodies_at_its_own_source_state` | Expectation mismatch (inspect per-test evidence) |
| history.rs:20670 | `an_inventor_angle_dimension_drives_its_angle_parameter` | Other reported refusal or report difference |
| history.rs:20723 | `an_inventor_axis_distance_dimension_drives_half_its_parameter` | Other reported refusal or report difference |
| history.rs:20530 | `an_inventor_extrude_distance_keeps_its_expression_and_follows_the_user_parameter` | Missing projected output (index) |
| history.rs:20530 | `an_inventor_extrude_distance_keeps_its_value_when_the_bound_parameter_differs` | Missing projected output (index) |
| history.rs:20836 | `an_inventor_part_keeps_its_parameter_expressions` | Other reported refusal or report difference |
| history.rs:20601 | `an_inventor_parts_hole_center_alignments_are_carried` | Other reported refusal or report difference |
| history.rs:6954 | `an_inventor_shaped_extrude_needs_confirmation_for_several_profiles` | Expectation mismatch (inspect per-test evidence) |
| history.rs:21148 | `an_omitted_base_region_does_not_discard_history_or_shift_body_colours` | Sketch history ownership |
| history.rs:21839 | `an_open_selected_curve_candidate_can_fall_back_to_a_confirmed_carrier` | Expectation mismatch (inspect per-test evidence) |
| history.rs:9836 | `an_ordinary_loft_refusal_keeps_its_reason_with_a_stored_result` | Missing projected output (Option) |
| cli.rs:3516 | `an_unchecked_partial_history_names_no_verify_only_when_it_was_passed` | Other reported refusal or report difference |
| history.rs:10077 | `an_unresolved_sketch_keeps_an_unused_3d_sketch_as_reference_geometry` | Missing projected output (Option) |
| history.rs:1857 | `an_unused_joint_origin_does_not_stop_later_body_history` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:3368 | `an_unwritable_sibling_keeps_the_written_bodys_appearance` | Expectation mismatch (inspect per-test evidence) |
| history.rs:16069 | `arc_angle_chamfers_keep_older_targets` | Missing projected output (Option) |
| history.rs:2036 | `as_built_joints_between_features_do_not_stop_history` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:8916 | `assembly::tests::a_design_inserted_into_this_one_is_placed_and_joined_as_a_whole` | Other reported refusal or report difference |
| assembly.rs:6096 | `assembly::tests::a_folded_fusion_root_keeps_the_history_no_component_owns` | Missing projected output (Option) |
| assembly.rs:8666 | `assembly::tests::a_frame_named_through_its_container_is_moved_into_the_part_it_is_on` | Other reported refusal or report difference |
| assembly.rs:9010 | `assembly::tests::a_grounded_nested_occurrence_keeps_its_world_placement` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:7173 | `assembly::tests::a_joint_picking_an_inserted_containers_child_keeps_its_source_world_pose` | Other reported refusal or report difference |
| assembly.rs:6306 | `assembly::tests::a_native_selection_of_the_same_sketch_does_not_stop_the_instance_check` | Missing projected output (Option) |
| assembly.rs:9173 | `assembly::tests::a_nested_occurrence_named_by_its_key_alone_is_found_inside_its_container` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:6233 | `assembly::tests::a_repeated_component_carries_a_sketch_at_the_only_fitting_instance` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:6288 | `assembly::tests::a_repeated_component_checks_every_curve_for_a_whole_sketch_selection` | Missing projected output (Option) |
| assembly.rs:6275 | `assembly::tests::a_repeated_component_uses_region_boundaries_to_place_a_sketch` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:6358 | `assembly::tests::each_components_own_history_comes_with_the_component` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:8982 | `assembly::tests::fixed_joints_join_the_placements_they_name` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:6166 | `assembly::tests::historical_face_metadata_carries_the_sketch_and_preserves_the_face_fallback` | Missing projected output (Option) |
| assembly.rs:6769 | `assembly::tests::joints_solve_in_timeline_order_not_id_order` | Expectation mismatch (inspect per-test evidence) |
| assembly.rs:6868 | `assembly::tests::revolute_limits_are_kept_and_a_one_sided_one_is_left_out` | Missing projected output (index) |
| history.rs:18401 | `assembly_cleanup_uses_automatic_names_from_the_renamed_prefix` | Expectation mismatch (inspect per-test evidence) |
| history.rs:11084 | `attached_plates_accept_explicit_single_base_profile_selections` | Missing projected output (Option) |
| history.rs:11084 | `attached_plates_name_base_profiles_that_cannot_be_proven` | Missing projected output (Option) |
| history.rs:11084 | `attached_plates_name_curved_base_profiles_and_thickness_edge_picks` | Missing projected output (Option) |
| history.rs:11084 | `attached_plates_refuse_unproven_nonrectangular_base_picks` | Missing projected output (Option) |
| history.rs:11084 | `attached_plates_use_the_actual_concave_base_edge_on_either_face_and_winding` | Missing projected output (Option) |
| history.rs:16875 | `blends_refuse_unsupported_dimensions` | Other reported refusal or report difference |
| history.rs:16890 | `blends_refuse_unsupported_dimensions_and_unordered_reference_faces` | Other reported refusal or report difference |
| history.rs:16671 | `blends_without_a_solidcraft_to_replay_the_history_are_refused` | Other reported refusal or report difference |
| history.rs:14532 | `body_mirrors_select_named_bodies_and_keep_the_plane` | Body or seed naming |
| history.rs:25411 | `body_moves_keep_resolved_transforms_and_selected_bodies` | Body or seed naming |
| history.rs:25582 | `body_moves_refuse_copies_unresolved_bodies_and_older_targets` | Body or seed naming |
| history.rs:7287 | `body_patterns_use_names_assigned_by_earlier_features` | Expectation mismatch (inspect per-test evidence) |
| history.rs:15383 | `booleans_map_target_tools_operation_and_retention` | Body or seed naming |
| history.rs:14055 | `bounded_conics_and_weighted_beziers_preserve_their_shape` | Design schema / identity mismatch |
| history.rs:3948 | `bounded_entry_recess_points_follow_the_existing_version_gate` | Expectation mismatch (inspect per-test evidence) |
| history.rs:8905 | `boxes_along_the_model_axes_become_solidcraft_boxes` | Expectation mismatch (inspect per-test evidence) |
| history.rs:23189 | `candidates_that_measure_alike_are_a_tie_unless_one_alone_has_the_source_faces` | Native fallback in feature projection |
| history.rs:7762 | `cc0_freecad_mirror_and_full_turn_match_recipe_volumes` | Other reported refusal or report difference |
| history.rs:18243 | `cc0_freecad_subshape_binder_keeps_the_earlier_pad` | Expectation mismatch (inspect per-test evidence) |
| history.rs:19342 | `cc0_spreadsheet_formulas_keep_their_decoded_parameter_dependencies` | Expectation mismatch (inspect per-test evidence) |
| history.rs:25853 | `checkpoint_backoff_keeps_three_edits_before_the_fourth_difference` | Expectation mismatch (inspect per-test evidence) |
| history.rs:26019 | `checkpoint_backoff_still_rejects_a_prefix_inside_the_final_shape` | Other reported refusal or report difference |
| history.rs:25965 | `checkpoint_backoff_stops_at_an_unmeasured_checkpoint_but_allows_an_extra_body` | Expectation mismatch (inspect per-test evidence) |
| history.rs:445 | `circles_points_and_unmappable_geometry_in_a_spatial_sketch_are_reported` | Expectation mismatch (inspect per-test evidence) |
| history.rs:15738 | `closed_circle_blends_keep_older_targets_and_non_circular_curves_refused` | Other reported refusal or report difference |
| history.rs:9036 | `coils_become_solidcraft_coils` | Expectation mismatch (inspect per-test evidence) |
| history.rs:9177 | `coils_solidcraft_cannot_build_flatten_the_history` | Expectation mismatch (inspect per-test evidence) |
| legacy.rs:1397 | `common::legacy::block_operand_tests::plane_and_unresolved_vertex_ends_use_typed_limits` | Direction schema validation |
| legacy_dress_up.rs:367 | `common::legacy::dress_up::generated_selection_tests::generated_bodies_are_picked_after_their_producer` | Design schema / identity mismatch |
| history.rs:7554 | `compatibility_floor_blocks_composite_chains_but_keeps_single_stages` | Expectation mismatch (inspect per-test evidence) |
| history.rs:7640 | `composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products` | Body or seed naming |
| history.rs:7622 | `composite_mirrors_chain_multiple_reflections_and_circular_copies` | Expectation mismatch (inspect per-test evidence) |
| history.rs:7496 | `composite_mirrors_multiply_the_previous_instance_set_in_order` | Expectation mismatch (inspect per-test evidence) |
| history.rs:10328 | `contour_flanges_keep_arc_entities_in_source_order` | Design schema / identity mismatch |
| history.rs:10328 | `contour_flanges_keep_the_open_section_bend_rule_and_signed_travel` | Design schema / identity mismatch |
| history.rs:10328 | `contour_flanges_report_unexpressible_sections_and_keep_the_source_geometry` | Design schema / identity mismatch |
| history.rs:25474 | `copying_body_moves_keep_the_source_and_name_the_copy` | Body or seed naming |
| history.rs:5059 | `cosmetic_hole_threads_keep_the_designation_and_resolved_bore` | Expectation mismatch (inspect per-test evidence) |
| history.rs:3829 | `counterbores_and_countersinks_keep_their_entry_dimensions` | Expectation mismatch (inspect per-test evidence) |
| history.rs:4630 | `curved_hole_placements_outside_the_face_or_inside_its_existing_hole_are_refused` | Missing projected output (Option) |
| history.rs:5723 | `curves_bounding_no_profile_a_feature_uses_are_written_as_construction` | Expectation mismatch (inspect per-test evidence) |
| tests.rs:119 | `design_history::body::tests::boolean_projection_keeps_both_operands` | Design schema / identity mismatch |
| ops.rs:1003 | `design_history::ops::face_extent_tests::face_origins_and_limits_preserve_historical_operands` | Design schema / identity mismatch |
| pattern.rs:1019 | `design_history::pattern::generated_seed_tests::generated_body_seeds_keep_the_producer_state_and_dependency` | Design schema / identity mismatch |
| pattern.rs:945 | `design_history::pattern::tests::seeds_the_mapper_cannot_repeat_are_stated_for_it_to_refuse` | Other reported refusal or report difference |
| tests.rs:97 | `design_history::sheet::tests::options_rules_and_fixed_flat_patterns_are_not_silently_dropped` | Expectation mismatch (inspect per-test evidence) |
| tests.rs:713 | `design_history::tests::only_a_group_of_sketches_inside_a_timeline_is_projected` | Missing projected output (Option) |
| tests.rs:158 | `design_history::tests::refused_sheet_rule_keeps_its_reason_on_the_native_row` | Design schema / identity mismatch |
| tests.rs:158 | `design_history::tests::structural_native_nodes_project_without_a_refusal` | Design schema / identity mismatch |
