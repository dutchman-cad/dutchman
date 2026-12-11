# Delta lane: Windows failure analysis

Baseline: a91c32d7, Windows log 149709120843. Scope: the 90 rows in sw5-delta.tsv. No test expectations or production behavior changed.

## Changes

- Current extent selections now name a feature result while keeping each resolved face identity. The projector explicitly requires this target kind. Historical input selections keep their input anchor and generated targets. This addresses the earlier extent-pick stop in the face/curved/shape-ended fixtures; downstream assertions still need CI.
- Unresolved point constructions omit `resolved` instead of stating null. This addresses the two copies of the typed-limit test and the unsupported vertex-end fixture (three schema failures).
- The sibling-edit fixture now states the required timeline kind (two schema failures).
- Five region fixture builders now apply their original selections after adding their boundaries: whole_and_trimmed_history_with, whole_and_notch_history, narrow_gap_history, narrow_annulus_history, shared_circle_regions. Previously their first conversion lost the operation to native before the referenced geometry existed. Dimensions, selections, and expectations are unchanged. This targets the selected-regions and whole/trimmed/annulus family, including its named negative refusal.

## Baseline groups (scripted, mutually exclusive)

Classification checks own-kind text first, topology proof next, schema errors next, then test file. Full matched panic blocks were extracted under .lane/panics.json; assertion left/right values were inspected, including null versus expected feature fields, Import versus PartialHistory, and the negative transition refusal mismatch.

### history.rs: 38

- `proved_consumed_boolean_tools_keep_names_only_on_044`
- `regular_explicit_pattern_locations_map_to_spacing_and_span`
- `revolve_construction_options_map_or_name_the_face_maker`
- `selecting_nested_loops_leaves_the_inner_one_a_hole`
- `shells_map_historical_input_faces_and_signed_direction`
- `solidcraft_region_centroids_are_refused_without_proven_interior_selections`
- `solid_edge_holes_keep_metric_threads_and_refuse_unresolved_entries`
- `solid_edge_hole_types_keep_their_resolved_dimensions`
- `solid_edge_protrusions_and_cutouts_keep_through_all_extents`
- `solver_only_sketch_relations_are_counted_without_flattening`
- `spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency`
- `spatial_044_extrudes_use_host_measurements_without_profile_inference`
- `spatial_044_older_targets_keep_the_legacy_sketch_bytes`
- `spatial_holes_keep_their_entry_position_and_inward_direction`
- `spheres_and_tori_become_solidcraft_primitives`
- `split_face_history_does_not_use_final_faces_or_native_tools`
- `split_face_history_maps_a_datum_plane_and_preserves_volume`
- `split_non_blind_extrudes_keep_one_source_outcome_and_each_draft`
- `split_pieces_that_cannot_be_told_apart_are_not_selected_later`
- `static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations`
- `stored_geometry_alone_becomes_an_import_without_lost_history`
- `stored_geometry_keeps_the_features_after_it`
- `stored_geometry_without_bodies_is_refused_specifically`
- `sweep_options_keep_their_units_and_result_mode`
- `through_all_cuts_accept_unique_generated_result_bodies`
- `through_all_cuts_require_a_body_before_the_cut_in_ordinal_order`
- `through_all_holes_drop_drill_points_on_every_target`
- `transition_geometry_unchanged_leaves_out_an_unmappable_cut_and_continues`
- `translated_attached_plates_keep_rectangular_and_concave_base_edges`
- `two_linear_stages_become_a_rectangular_pattern`
- `unproved_consumed_boolean_tools_remain_blocked_on_every_target`
- `unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals`
- `unresolved_revolve_does_not_take_extra_regions_needed_by_later_cuts_and_a_fillet`
- `unresolved_revolve_keeps_construction_and_reference_helpers`
- `unsupported_end_combinations_keep_specific_refusals`
- `used_datum_helpers_keep_the_resolved_dependent_sketch_and_replay`
- `vertical_axis_angles_use_a_fixed_construction_axis_and_keep_the_parameter`
- `virtual_relations_are_counted_and_inactive_or_disabled_relations_are_quiet`

### topology: 5

- `resolved_curved_ends_use_interior_surface_picks_and_keep_the_version_gate`
- `resolved_face_ends_and_starts_use_solidcraft_picks`
- `spatial_hole_arrays_refuse_unproven_entries_and_unsupported_placements`
- `splitting_by_faces_of_the_final_model_is_refused_by_name`
- `unresolved_circular_trims_keep_a_named_reason`

### assembly.rs: 2

- `saved_wire_edges_keep_the_solid_appearance_in_each_placement`
- `saved_wire_edges_keep_the_solid_bodys_original_name`

### own-kind: 25

- `selected_regions_resolve_their_shared_circle_before_choosing_points`
- `shape_ended_extrudes_name_unresolved_targets`
- `shape_ended_extrudes_refuse_multiple_target_faces`
- `shape_ended_extrudes_use_the_resolved_planar_face`
- `slanted_face_starts_and_ends_map_only_on_supported_targets`
- `spatial_044_extrudes_require_a_planar_loop_and_source_proof`
- `sweeps_solidcraft_would_build_differently_flatten_the_history`
- `tests::import_only_and_unmapped_features_keep_step_and_report_each_feature`
- `topological_body_arcs_use_the_shared_exact_circle_measurements`
- `topological_closed_chains_refuse_unproven_traversal_with_twist_and_scale`
- `topological_closed_sweep_paths_keep_the_traversal_refusal`
- `topological_histories_keep_the_original_position_when_the_source_cannot_be_compared`
- `topological_paths_keep_a_named_refusal_for_older_targets_and_missing_replays`
- `topological_paths_refuse_disconnected_input_geometry_before_replay`
- `topological_sketch_wires_resolve_only_to_their_own_exact_curves`
- `transition_geometry_absent_still_blocks_an_unmappable_cut`
- `transition_geometry_changed_still_blocks_an_unmappable_cut`
- `trimmed_annulus_narrower_than_merged_boundary_displacement_is_refused`
- `trimmed_belt_tooth_gap_maps_without_changing_existing_point_bytes`
- `trimmed_narrow_annulus_and_its_disc_select_exactly_their_own_interiors`
- `two_sided_plane_ended_extrudes_after_bodies_end_at_a_blind_distance`
- `unsupported_modify_options_explain_what_stops_history`
- `whole_regions_keep_their_boundaries_beside_a_notch_another_consumer_selects`
- `whole_regions_keep_their_boundaries_beside_another_consumers_trimmed_regions`
- `wider_trimmed_annulus_with_merged_centres_is_inside_source_and_written_regions`

### helpers.rs: 4

- `shape_binder_source_plane_is_carried_in_the_attached_sketch`
- `unused_coordinate_system_does_not_flatten_a_pad`
- `used_point_reports_the_missing_dependent_placement`
- `used_subshape_binder_reports_missing_source_geometry`

### schema: 6

- `testing::design::legacy::block_operand_tests::plane_and_unresolved_vertex_ends_use_typed_limits`
- `testing::design::legacy::sibling_edit_tests::editing_a_sibling_keeps_the_original_design_operands`
- `tests::common::legacy::block_operand_tests::plane_and_unresolved_vertex_ends_use_typed_limits`
- `tests::common::legacy::sibling_edit_tests::editing_a_sibling_keeps_the_original_design_operands`
- `tests::unsupported_joint_families_and_fixed_limits_have_specific_notes`
- `unsupported_plane_and_vertex_extrude_ends_name_the_blocker`

### tests.rs: 8

- `tests::cadir_joint_families_and_independent_bounds_are_mapped`
- `tests::freecad_refusals_stop_the_prefix_and_keep_later_sketches`
- `tests::joints_core_left_out_are_reported_only_when_the_macro_cannot_build_them`
- `tests::partial_history_keeps_pad_and_sketch_beside_the_final_step`
- `tests::partial_prefix_uses_timeline_order_and_excludes_suppressed_features`
- `tests::shared_mapping_failure_keeps_later_sketches_but_no_later_solids`
- `tests::sketch_constraints_keep_their_evaluated_dimensions`
- `tests::synthetic_histories_match_macro_goldens`

### topological_edges.rs: 2

- `topological_paths_prove_every_edge_and_refuse_ambiguous_or_split_bodies`
- `unchecked_topological_histories_keep_the_original_visible`

## Remaining and validation

No passing-test count is claimed: execution is prohibited on this lane. All 90 assigned tests require a Windows CI rerun. Changes target the concrete causes above, not all baseline groups. Remaining causes include historical sweep rails (seven own-kind reports and two other topological rows), unsupported modify operands, spatial sketch evidence, input-state ownership for split/shell/hole operations, stored imports, constraints, patterns, transition refusals, FreeCAD mapping and joint families (including rack_pinion schema rejection), and saved-wire body naming. These remain unresolved in this patch; negative expectations were not relaxed.

Shared helper changes are limited to legacy.rs: extent_faces, resolved, and its schema tests. No projector or other lane helper modules changed.

Checks: git diff --check passed before final formatting. Initial cargo fmt --all --check found formatting in the new regression test; cargo fmt --all applied it. No builds, tests, generators, or buildq jobs were started. Targeted Windows history tests and the shared-helper consumers in dutchman-solidcraft, dutchman-solidworks, and dutchman-freecad still need CI.
