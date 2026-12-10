# Assigned history failures

Status: incomplete; this change does not resolve all 157 assigned failures. No assertion was weakened and no existing test was rewritten or removed.

## Primitive fixture cause

The legacy adapter converted sphere, torus, block, and placed cylinder/cone operations to native features. Added a separate additive fixture helper that states these as design `primitive` operations with typed dimensions, resolved frames, and solid outputs. The existing primitive projection reader then receives them. Matrix columns preserve the placed shapes’ frames; full spheres and tori receive a perpendicular frame around their stated axis. Added a typed cadmpeg Primitive serialization regression test covering all five shapes.

Direct coverage includes `spheres_and_tori_become_solidcraft_primitives`, `placed_cylinders_and_cones_become_solidcraft_primitives`, and `boxes_along_the_model_axes_become_solidcraft_boxes`. Assigned failures at Ball now get past the missing primitive conversion, but Boolean operands and body identity/evaluation plumbing remain unresolved. Do not count those tests as passing.

## Remaining causes

The adapter still falls back to native for blends, patterns, base features, face operations, body splits/combinations, and sheet operations beyond its base-flange case. Extrude/revolve and hole adapters reject richer selection, construction, and termination shapes. There are also projection/schema mismatches: the blend reader consumes groups whereas cadmpeg 2030033 writes sets/controls. Historical topology must come from design evaluations (the projection calls states::input_topology), so translating just an edge or face pick is insufficient. The current fixture adapter drops legacy feature outputs; primitive Boolean tests additionally need their producer identities represented through evaluations. These are unresolved implementation work, not a machine or authorization blocker.

## Assigned inventory, grouped by first blocked fixture feature

All groups below require CI reruns. Apart from the primitive conversion described above, their causes are unchanged and they are expected still to fail. Feature labels identify the fixture families; several labels span more than one operation kind.

### Ball (9)

- `a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies`
- `booleans_map_target_tools_operation_and_retention`
- `closed_circle_blends_keep_older_targets_and_non_circular_curves_refused`
- `coils_map_signed_extents_and_reverse_the_axis_and_turning_flag_together`
- `every_measured_replay_difference_removes_the_edited_body_and_reports_the_amount`
- `generated_combine_tools_require_a_single_declared_producer_result`
- `primitives_solidcraft_cannot_place_flatten_the_history`
- `proved_consumed_boolean_tools_keep_names_only_on_044`
- `unproved_consumed_boolean_tools_remain_blocked_on_every_target`

### Base (1)

- `imported_thread_without_input_keeps_the_unproven_note`

### Base Feature 1 (7)

- `a_base_feature_imports_its_own_body_when_the_source_keeps_it`
- `a_base_feature_is_imported_where_it_stands_in_the_timeline`
- `a_base_feature_proven_to_hold_no_bodies_builds_nothing`
- `a_face_extrude_reapplied_to_a_base_body_stored_as_the_design_ends_is_refused`
- `a_resolved_selection_of_a_captured_base_body_is_not_ambiguous`
- `an_empty_base_region_does_not_consume_an_import_name`
- `an_omitted_base_region_does_not_discard_history_or_shift_body_colours`

### Base sketch (1)

- `an_unresolved_sketch_is_a_named_loss_and_the_extrude_using_its_curves_still_maps`

### BaseFlange 1 (1)

- `a_base_flange_becomes_a_solidcraft_sheet_under_a_rule_of_its_thickness`

### Block (28)

- `a_hole_on_a_face_the_box_primitive_lacks_still_refuses`
- `a_hole_on_the_face_of_a_box_primitive_maps`
- `a_hole_touching_its_square_from_inside_is_named_by_a_point_between_them`
- `a_hole_touching_its_square_keeps_the_refusal_before_solidcraft_054`
- `a_loop_around_another_loop_the_selection_names_is_a_ring_and_a_disc`
- `a_missing_recipe_uses_final_geometry_only_without_later_body_changes`
- `a_native_pick_of_the_one_region_gets_the_sketch_copy_without_its_dividers`
- `a_profile_region_is_inferred_when_only_one_candidate_measures_as_the_source`
- `a_sketchless_extrude_whose_body_a_later_fillet_changes_says_why_it_stops`
- `a_through_all_hole_proves_a_whole_region_extrusion_cap`
- `a_tilted_coil_profile_is_moved_with_a_note_and_an_axial_one_is_untouched`
- `an_inferred_partial_profile_needs_known_bodies_at_its_own_source_state`
- `feature_profiles_do_not_treat_reference_axes_as_profile_geometry`
- `feature_profiles_keep_original_geometry_for_targets_before_045`
- `feature_profiles_require_an_earlier_active_resolved_planar_sketch`
- `feature_profiles_still_compare_the_selected_area_with_the_source_cap`
- `feature_profiles_take_the_complete_bound_sketch_for_extrudes_and_revolves`
- `parallel_plane_ended_extrudes_use_free_to_object_points`
- `selected_regions_resolve_their_shared_circle_before_choosing_points`
- `split_object_ends_round_trip_like_one_symmetric_sweep`
- `trimmed_annulus_narrower_than_merged_boundary_displacement_is_refused`
- `trimmed_belt_tooth_gap_maps_without_changing_existing_point_bytes`
- `trimmed_narrow_annulus_and_its_disc_select_exactly_their_own_interiors`
- `two_sided_extrudes_reach_an_object_against_the_normal`
- `unsupported_plane_and_vertex_extrude_ends_name_the_blocker`
- `whole_regions_keep_their_boundaries_beside_a_notch_another_consumer_selects`
- `whole_regions_keep_their_boundaries_beside_another_consumers_trimmed_regions`
- `wider_trimmed_annulus_with_merged_centres_is_inside_source_and_written_regions`

### Contour flange (3)

- `contour_flanges_keep_arc_entities_in_source_order`
- `contour_flanges_keep_the_open_section_bend_rule_and_signed_travel`
- `contour_flanges_report_unexpressible_sections_and_keep_the_source_geometry`

### Copies (6)

- `a_feature_pattern_names_its_seed`
- `a_mirror_of_features_becomes_a_solidcraft_mirror`
- `body_patterns_resolve_generated_and_input_state_seeds`
- `composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products`
- `pattern_refusals_identify_the_unrepresentable_option`
- `unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals`

### Cutting plane (1)

- `a_body_split_uses_the_signed_offset_datum_frame`

### Draft1 (4)

- `a_fixed_plane_draft_pulls_along_its_neutral_faces_outward_normal`
- `a_flipped_draft_pulls_against_its_neutral_face_and_writes_the_angles_size`
- `drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason`
- `drafts_that_are_not_mapped_yet_are_refused_by_name`

### Edge treatment (12)

- `a_chord_length_fillet_maps_to_solidcraft_s_chord_style`
- `a_distance_angle_chamfer_requires_perpendicular_input_faces`
- `a_fillet_remains_mapped_when_standing_up`
- `a_prefix_inside_the_source_shape_is_not_kept_when_only_a_blend_follows`
- `a_replay_that_runs_out_of_time_refuses_the_blend`
- `blends_on_a_full_circle_need_the_circle_its_faces_and_the_source_cut`
- `blends_refuse_missing_foreign_or_ambiguous_input_geometry`
- `blends_refuse_unsupported_dimensions`
- `blends_refuse_unsupported_dimensions_and_unordered_reference_faces`
- `blends_without_a_solidcraft_to_replay_the_history_are_refused`
- `checkpoint_backoff_still_rejects_a_prefix_inside_the_final_shape`
- `unequal_chamfers_need_their_face_on_the_source_body_and_in_solidcraft`

### Face extent (22)

- `a_face_at_an_angle_to_the_sketch_is_gated_to_solidcraft_0_44`
- `a_later_face_end_can_select_the_first_half_of_a_split_extrude`
- `analytic_terminal_bands_keep_exact_carriers_trims_and_target_gates`
- `circular_extent_faces_preserve_geometry_on_older_targets`
- `circular_extent_faces_use_the_earlier_bodys_placement`
- `classified_circular_extent_faces_use_the_outer_trim`
- `face_selections_that_cannot_be_placed_stop_the_history`
- `nonplanar_extent_starts_keep_a_named_reason`
- `planar_circular_and_mixed_boundaries_supply_extent_picks`
- `plane_ended_extrudes_after_bodies_end_at_a_blind_distance`
- `plane_ended_extrudes_after_bodies_end_on_a_face_surface`
- `plane_ended_extrudes_after_bodies_name_the_release_for_older_targets`
- `plane_ended_extrudes_after_bodies_refuse_a_plane_behind_the_start`
- `plane_started_extrudes_start_at_the_plane_offset`
- `resolved_curved_ends_use_interior_surface_picks_and_keep_the_version_gate`
- `resolved_face_ends_and_starts_use_solidcraft_picks`
- `shape_ended_extrudes_name_unresolved_targets`
- `shape_ended_extrudes_refuse_multiple_target_faces`
- `shape_ended_extrudes_use_the_resolved_planar_face`
- `slanted_face_starts_and_ends_map_only_on_supported_targets`
- `two_sided_plane_ended_extrudes_after_bodies_end_at_a_blind_distance`
- `unresolved_circular_trims_keep_a_named_reason`

### Face extrude (12)

- `a_face_moved_along_its_normal_becomes_an_offset_face_at_a_point_inside_it`
- `a_historical_face_extrude_without_a_replay_waits_for_one`
- `a_historical_face_is_deleted_by_a_point_inside_it`
- `a_native_face_deletion_is_refused_for_its_selection`
- `a_one_sided_partial_revolve_of_a_face_across_its_axis_is_refused`
- `a_revolve_of_a_historical_face_waits_for_the_replay_that_proves_the_face`
- `face_extrudes_start_on_their_own_proven_profile_face`
- `offset_face_body_binding_preserves_older_targets`
- `rotated_and_slid_faces_are_refused_for_their_motion`
- `shells_map_historical_input_faces_and_signed_direction`
- `split_face_history_maps_a_datum_plane_and_preserves_volume`
- `transform_faces_require_a_replay_proof`

### Face loft (2)

- `a_loft_section_of_several_faces_is_refused`
- `a_loft_section_that_is_a_historical_face_waits_for_the_replay_that_proves_it`

### Hole (12)

- `a_directed_oblique_hole_on_a_historical_cylinder_keeps_its_axis`
- `a_hole_on_a_historical_plane_is_proven_against_the_cap_it_drills_into`
- `a_hole_that_is_not_along_a_radius_of_its_historical_cylinder_says_so`
- `a_radial_hole_on_a_historical_cylinder_starts_where_its_placement_says`
- `holes_refuse_unproven_faces_and_unsupported_geometry`
- `native_threads_and_exit_treatments_are_refused`
- `pointed_to_face_holes_still_require_a_proven_earlier_cap`
- `solid_edge_holes_keep_metric_threads_and_refuse_unresolved_entries`
- `spatial_hole_arrays_refuse_unproven_entries_and_unsupported_placements`
- `spatial_holes_keep_their_entry_position_and_inward_direction`
- `unsupported_hole_ends_have_specific_reasons`
- `unsupported_hole_forms_have_specific_reasons`

### Modify (5)

- `body_mirrors_select_named_bodies_and_keep_the_plane`
- `body_moves_keep_resolved_transforms_and_selected_bodies`
- `body_moves_refuse_copies_unresolved_bodies_and_older_targets`
- `copying_body_moves_keep_the_source_and_name_the_copy`
- `unsupported_modify_options_explain_what_stops_history`

### Offset datum (1)

- `an_offset_datum_with_independent_sketch_consumers_does_not_stop_history`

### Outcome-only panic (inspect fixture) (4)

- `a_corner_that_leaves_its_body_unchanged_needs_no_feature`
- `an_annulus_disc_and_remote_region_cannot_claim_uniqueness_from_shared_centroids`
- `an_incomplete_alternative_cannot_make_a_matching_region_look_unique`
- `candidates_that_measure_alike_are_a_tie_unless_one_alone_has_the_source_faces`

### Paste 1 (1)

- `pasted_copies_are_imported_where_the_paste_stands_in_the_timeline`

### Plate (4)

- `a_plate_attached_along_two_edges_is_one_flange_on_both`
- `a_plate_starting_at_the_outer_face_is_the_same_edge_flange`
- `an_attached_plate_and_its_bend_become_one_edge_flange`
- `an_attached_plate_that_is_not_a_plain_edge_flange_is_refused`

### Ring (6)

- `directed_trimmed_revolves_select_the_interior_of_each_half_disc`
- `every_non_angle_revolve_end_has_a_specific_refusal`
- `one_sided_revolves_keep_selected_curves_and_a_sketch_axis`
- `surface_revolves_of_open_curve_chains_take_them_as_curves`
- `unresolved_revolve_inputs_name_the_missing_operand`
- `unresolved_revolve_keeps_construction_and_reference_helpers`

### Sheet wall (4)

- `edge_flanges_pick_their_own_input_edges_and_keep_dimensions`
- `edge_flanges_refuse_bases_without_a_proven_rectangular_body`
- `edge_flanges_refuse_final_body_edge_selections`
- `hems_explain_the_form_or_dimension_that_cannot_be_expressed`

### Sketch (1)

- `freecad_periodic_spline_recipes_keep_their_history`

### Split (7)

- `a_body_split_by_a_flat_face_splits_along_its_plane`
- `a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane`
- `a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason`
- `a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason`
- `a_split_of_a_body_that_exists_only_earlier_imports_it_first`
- `new_split_paths_flatten_with_a_named_reason_below_the_release_window`
- `splitting_by_faces_of_the_final_model_is_refused_by_name`

### Through cut (2)

- `split_through_all_cuts_match_the_symmetric_volume`
- `through_all_cuts_require_a_body_before_the_cut_in_ordinal_order`

### history cadmpeg decodes: its 2 features are kept in their native form (1)

- `periodic_spline_profiles_keep_editable_history_and_profile_selections`

## Checks

No cargo commands, builds, or tests were run, as requested. Standalone rustfmt was run on the new helper. The initial rustfmt invocation was unavailable on PATH; the installed toolchain binary succeeded. The typed schema regression and affected history tests still need GitHub CI execution, including the 0.18.2 round trips.
