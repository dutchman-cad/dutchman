# Lane C: history panic investigation

Status: **partial implementation; the brief is not complete**. No assigned test is claimed
passing without a CI run. All 144 assigned test names are grouped below. No assertions were
weakened and no tests were removed or rewritten.

## Changes

`ir_wire::to_value` previously projected features and sketches, but not parameters. The loft,
sweep, and spatial fixture builders immediately read `model.parameters` back and panic before
conversion. The view now adds parameters from the existing complete scope reader, retaining
identity, ownership, expressions and dependency identities, sorting by source position, and
converting display degrees back to model-history radians. An empty design parameter arena
leaves the existing Onshape namespace fallback available.

A synthetic core regression test checks length, angle units, feature ownership, source order,
and write/read/write equality. The document still stores history only in `design`;
`from_value` continues removing projected model rows.

## Remaining causes

The test fixture adapter `tests/common/legacy.rs` explicitly discards sketch constraints and
supports only a subset of operations. In particular it does not translate loft, sweep,
spatial sketch, split, split-face, pattern, draft, and blend operations. Parameter-row fixes
allow affected fixture builders to proceed but cannot make those operations map. Historical
input topology, history bodies, source outputs, and multi-loop profile choices also need
faithful design-layer fixture representations. Missing report entries and written commands
are often consequences of those losses, rather than moved report fields. These are unresolved;
changing the expectations to accept fallback would weaken the original tests.

The per-test groups below distinguish the directly identified parameter panic from the
remaining migration work. JSON index panics have no source line in the supplied TSV, so their
subgroups are provisional and need a targeted rerun to resolve the exact first missing row.

## Checks

- No cargo commands, builds, tests, commits, pushes, or GitHub calls were run.
- Passed: rustfmt --check on both changed Rust files, git diff --check, and
  python3 scripts/changelog.py check. The first bare rustfmt invocation was unavailable
  on PATH; the installed 1.99.1 toolchain binary completed formatting successfully.
- Still required: core regression test, all 144 assigned history tests, and the 0.18.2
  round-trip job in CI. The original full logs remain the baseline; no new runtime evidence
  is available.

## Missing parameter rows (initial panic addressed; downstream behavior unverified)

- `a_blocker_keeps_the_prefix_and_later_resolved_sketches`
- `a_complete_replay_difference_checks_checkpoints_before_discarding_the_prefix`
- `a_later_unresolved_sketch_is_reported_without_losing_the_prefix`
- `a_loft_along_a_guide_rail_keeps_its_rail`
- `a_loft_between_sketch_profiles_becomes_a_solidcraft_loft`
- `a_loft_inside_an_assembly_keeps_its_own_sketches`
- `a_loft_rail_of_edges_is_refused`
- `a_loft_section_taking_several_loops_of_its_sketch_is_refused`
- `a_native_symmetric_extrude_keeps_its_literal_distance`
- `a_nonplanar_attachment_keeps_reference_curves_and_independent_features`
- `a_partial_assembly_part_keeps_its_features_then_removes_their_bodies_and_imports_the_rest`
- `a_partial_assembly_part_without_named_bodies_keeps_the_hidden_history`
- `a_partial_component_is_hidden_in_every_assembly_placement`
- `a_partial_component_is_hidden_through_repeated_subassemblies`
- `a_partial_history_for_a_solidcraft_without_the_remove_feature_keeps_the_hidden_history`
- `a_partial_part_keeps_its_features_then_removes_their_bodies_and_imports_the_rest`
- `a_partial_part_without_named_bodies_keeps_the_hidden_history`
- `a_retained_prefix_with_a_measured_source_state_difference_uses_the_final_import`
- `a_single_curve_whole_sketch_maps_as_a_sweep_path`
- `a_spatial_sketch_becomes_a_3d_sketch_and_a_sweep_follows_its_curves`
- `a_sweep_along_a_curve_a_spatial_sketch_could_not_carry_stops_the_history_there`
- `a_sweep_along_sketch_curves_becomes_a_solidcraft_sweep`
- `a_sweep_along_the_3d_curves_of_an_unresolved_sketch_still_maps`
- `a_sweep_guide_rail_keeps_its_sketch_and_curve_selection`
- `a_sweep_inside_an_assembly_keeps_its_own_sketches`
- `a_sweep_selecting_spatial_curves_by_native_records_is_a_precise_reason`
- `a_whole_sketch_loft_rail_is_its_one_curve`
- `an_extrude_distance_follows_the_parameter_that_sets_it`
- `an_extrude_distance_keeps_its_value_when_no_single_parameter_matches`
- `an_inventor_angle_dimension_drives_its_angle_parameter`
- `an_inventor_axis_distance_dimension_drives_half_its_parameter`
- `an_inventor_extrude_distance_keeps_its_expression_and_follows_the_user_parameter`
- `an_inventor_extrude_distance_keeps_its_value_when_the_bound_parameter_differs`
- `an_ordinary_loft_refusal_keeps_its_reason_with_a_stored_result`
- `an_unresolved_sketch_keeps_an_unused_3d_sketch_as_reference_geometry`
- `assembly_cleanup_uses_automatic_names_from_the_renamed_prefix`
- `before_0_44_a_sweep_along_an_unresolved_sketch_keeps_the_original_geometry`
- `checkpoint_backoff_keeps_three_edits_before_the_fourth_difference`
- `checkpoint_backoff_stops_at_an_unmeasured_checkpoint_but_allows_an_extra_body`
- `circles_points_and_unmappable_geometry_in_a_spatial_sketch_are_reported`
- `flattened_history_keeps_mapped_sketches_hidden_in_source_order`
- `flattened_history_leaves_out_a_sketch_that_does_not_map`
- `flattened_history_leaves_out_a_sketch_with_an_unresolved_plane`
- `generated_loft_apex_names_do_not_shadow_source_features`
- `guide_rails_cannot_be_combined_with_sweep_options`
- `loft_sections_in_one_sketch_keep_their_selected_regions`
- `loft_settings_audit_preserves_source_order_and_two_section_mode`
- `lofts_solidcraft_would_build_differently_flatten_the_history`
- `native_loft_profiles_name_the_missing_section_geometry`
- `native_parameters_do_not_change_a_fallback_without_mapped_sketches`
- `nonuniform_spline_sweep_paths_expand_the_source_curve`
- `partial_assembly_history_keeps_reference_sketches_without_a_body_prefix`
- `partial_history_appearance_bindings_reach_the_visible_original`
- `partial_history_is_independent_of_the_native_source_format`
- `partial_history_keeps_a_sketch_without_a_timeline_row`
- `path_patterns_use_mapped_sketch_curves_and_arc_length_spacing`
- `reference_sketches_preserve_duplicate_source_names`
- `resolved_loft_point_ends_become_sketch_points`
- `ruled_and_surface_lofts_map_to_what_solidcraft_builds`
- `sketch_choice_keeps_required_profiles_but_not_reference_sketches`
- `solidcraft_loft_volume_control_for_issue_792`
- `spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency`
- `spatial_044_extrudes_require_a_planar_loop_and_source_proof`
- `spatial_044_extrudes_use_host_measurements_without_profile_inference`
- `spatial_044_independent_sketches_survive_an_earlier_blocker`
- `spatial_044_older_targets_keep_the_legacy_sketch_bytes`
- `sweep_options_keep_their_units_and_result_mode`
- `sweeps_solidcraft_would_build_differently_flatten_the_history`
- `vertical_axis_angles_use_a_fixed_construction_axis_and_keep_the_parameter`
- `whole_sketch_paths_require_one_non_construction_curve`

## Operations, selections, state binding, and report rows (unresolved)

- `a_body_split_by_a_datum_plane_keeps_each_piece_named`
- `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane`
- `a_consumed_body_without_a_producer_reuses_the_body_it_is_a_state_of`
- `a_face_colour_becomes_a_face_look_on_that_face`
- `a_fillet_of_tangency_weight_one_maps_as_a_circular_fillet`
- `a_historical_face_without_edge_geometry_is_refused_for_that_reason`
- `a_hole_on_a_historical_plane_the_cube_never_had_is_refused`
- `a_measured_difference_keeps_the_source_base_before_the_failed_edit`
- `a_missing_recipe_imports_its_stored_result_and_a_later_fillet_maps`
- `a_new_body_extrude_to_a_historical_curved_face_imports_its_result_and_later_features_continue`
- `a_refused_curved_end_imports_its_stored_new_body_and_later_features_continue`
- `a_split_face_that_cannot_be_mapped_is_left_out_and_the_history_continues`
- `a_split_of_a_base_features_body_does_not_import_it_twice`
- `a_split_places_a_body_moved_by_its_own_transform_before_naming_the_pieces`
- `a_split_reuses_a_base_import_selected_by_the_final_body_identity`
- `a_split_with_a_native_target_splits_the_body_it_consumed`
- `a_stepped_shape_target_keeps_a_named_stop`
- `a_stored_result_reports_an_external_profile_only_for_the_affected_feature`
- `an_extrude_whose_region_differs_from_the_source_end_cap_is_blocked`
- `an_extrude_with_no_end_cap_in_the_model_is_kept_but_its_profile_is_unproven`
- `blends_keep_multiple_picks_and_groups_and_refuse_repeated_geometry_and_weights`
- `body_moves_rebuild_from_a_captured_base_with_two_identity_aliases`
- `closed_blends_distinguish_missing_historical_carriers_from_non_circular_curves`
- `closed_circle_blends_refuse_ellipses_whose_samples_alias_a_circle`
- `compatibility_floor_blocks_composite_chains_but_keeps_single_stages`
- `curved_end_joins_unrelated_refusals_and_missing_results_still_stop`
- `curved_hole_entries_keep_older_targets_open_with_a_named_blocker`
- `curved_hole_entries_require_replay_even_when_the_plane_is_known`
- `cylindrical_drafts_select_the_wall_and_write_both_taper_directions`
- `drafts_require_selected_faces_on_the_target_body`
- `edge_flanges_refuse_unproven_picks_and_unexpressible_options`
- `helical_sweeps_block_history_for_the_compatibility_floor`
- `helical_sweeps_keep_the_profile_axis_law_hand_and_operation`
- `historical_curved_end_requires_bounded_states_and_unique_face_membership`
- `measured_inference_precedes_an_eligible_stored_result`
- `missing_recipes_without_a_stored_result_and_cuts_still_stop`
- `offset_faces_count_live_bodies_instead_of_source_aliases`
- `offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input`
- `offset_faces_refuse_faces_of_several_bodies_or_without_an_owner`
- `offset_faces_refuse_input_topology_without_unique_body_ownership`
- `opaque_generated_edge_identities_are_supported_cadir_but_need_source_geometry`
- `shells_require_their_own_historical_input_faces`
- `sketch_entity_distances_keep_expressions_driving_geometry`
- `split_face_history_does_not_guess_projection_or_tool_extension`
- `split_face_history_does_not_use_final_faces_or_native_tools`
- `split_face_history_maps_flat_tool_faces_to_their_plane`
- `split_face_history_refuses_tool_faces_it_cannot_extend_to_one_plane`
- `split_face_history_refuses_unresolved_tool_faces_and_unextended_tools`
- `through_next_extrudes_keep_fixture_geometry_without_input_faces`
- `through_next_extrudes_require_input_geometry_and_result_replay`
- `variable_fillet_generated_edge_without_radius_origin_keeps_source_geometry`
- `variable_fillet_without_radius_origin_keeps_source_geometry`
- `whole_sketch_sheet_extrudes_keep_open_curves`

## Profile and sketch geometry migration (unresolved)

- `a_circle_keeps_its_closed_periodic_spline_hole`
- `a_clamped_nonperiodic_closed_spline_also_bounds_a_hole`
- `a_curve_another_feature_names_stays_real_geometry`
- `explicit_regions_keep_unused_layout_lines_out_of_their_holes`
- `opening_the_spline_does_not_infer_a_hole`
- `overlapping_crossing_curves_keep_the_refusal`
- `weighted_periodic_splines_name_solidcrafts_missing_weights`

## Missing historical topology and body rows (unresolved)

- `a_split_with_several_consumed_history_bodies_is_refused_by_name`
- `arc_angle_chamfers_keep_older_targets`
- `attached_plates_accept_explicit_single_base_profile_selections`
- `attached_plates_name_base_profiles_that_cannot_be_proven`
- `attached_plates_name_curved_base_profiles_and_thickness_edge_picks`
- `attached_plates_refuse_unproven_nonrectangular_base_picks`
- `attached_plates_use_the_actual_concave_base_edge_on_either_face_and_winding`
- `curved_hole_placements_outside_the_face_or_inside_its_existing_hole_are_refused`
- `translated_attached_plates_keep_rectangular_and_concave_base_edges`

## Constraint and parameter binding migration (unresolved)

- `freecad_cc0_negative_distance_replays_without_flattening`
- `multibody_blends_keep_unsupported_dimensions_refused`
- `signed_axis_dimensions_keep_their_expression_and_drive_positive_magnitudes`
- `solver_only_sketch_relations_are_counted_without_flattening`
- `virtual_relations_are_counted_and_inactive_or_disabled_relations_are_quiet`
