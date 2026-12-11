# Failure triage: sw3-rest-b

Input: 162 assigned Windows failures at 6c88ba19, cadmpeg 5f5928f334.
Grouping was computed before editing with `.lane/group_failures.py`; the refined
classification below uses each test's last panic block from the supplied CI log.
Counts describe the original failures, **not verified passes**.

## Changes

- `legacy_sketches.rs`: resolve a feature profile through its producer's planar
  sketch and encode a typed extrusion/revolution, rather than a native fallback.
  Existing region conversion and timeline checks still apply. Missing producers
  remain refused; no expectations were relaxed.
- `legacy.rs`: normalize plane normals and axes while retaining origins and signed
  distances. This addresses nine unit-direction schema failures, including the
  duplicated adapter regression compiled into two crates.
- `legacy.rs`: wrap native extent-face labels in NativeName, preserving their
  refusal path instead of failing deserialization.
- `legacy_body.rs` and `legacy_dress_up.rs`: reuse generated selections for Boolean
  operands and qualify local body labels. Generated producer anchors remain pinned.
  The generated-selection regression's expected identity changes from `cube` to
  `test:historical:body#cube`: same synthetic body and producer, schema-qualified
  spelling only; conversion behavior is unchanged.
- `legacy.rs` and core `design_history/ops.rs`: encode sheets as typed sheet output
  and project them as `solid: false`, retaining existing writer release gates.
- Added producer-profile and sheet-output regressions. Existing plane endpoint and
  generated-selection schema tests exercise the other fixes.

These helpers are shared by SolidCraft integration tests and core testing adapters.
Shared helper changes are limited to the four legacy files listed above. The only
production change is recognition of typed sheet outputs in `ops.rs`.

## Remaining work and validation

No tests or builds were run, as required by this lane's brief. All 162 original
failures need CI reruns; no fixed count is claimed. In particular, repeated-member
selections, unread Boolean target schema, spatial/loft operand schema, spline
relations, native-operation cases beyond feature profiles, and replay/placement
failures remain unresolved by this patch. Negative assertions and goldens are
unchanged apart from the equivalent qualified synthetic identity described above.
No native decoding or fixture files were added.

Checks: `cargo fmt --all` completed; `git diff --check` and `python3 scripts/changelog.py check` passed. Runtime, type-check,
clippy, and targeted tests remain for CI. No buildq job was submitted.

## Original failure groups

| Cause | Count | Change / remaining |
| --- | ---: | --- |
| Other projection, replay, or expectation mismatch | 93 | Unresolved; rerun and diagnose |
| Native fallback hides typed operation | 31 | Producer profiles and generated operands addressed; other native fallbacks remain |
| Expected output missing (needs rerun after adapter fixes) | 17 | Unresolved; rerun and diagnose |
| Plane directions not normalized | 9 | Plane normalization; awaiting CI |
| Other operand schema mismatches | 5 | Unresolved; rerun and diagnose |
| Repeated selection members | 3 | Unresolved; rerun and diagnose |
| Unread Boolean target schema | 2 | Unresolved; rerun and diagnose |
| Generated body labels not qualified | 2 | Qualified local identities; awaiting CI |

### Other projection, replay, or expectation mismatch (93)

- `directed_trimmed_revolves_select_the_interior_of_each_half_disc`
- `drafted_same_side_spans_keep_their_refusal_on_052`
- `entry_recesses_write_flat_tips_only_for_new_targets`
- `extrude_output_consumed_by_a_later_join_keeps_its_history_binding_and_replays`
- `fixed_curves_hold_the_radius_and_ellipse_radius_dimensions_use_the_minor_radius`
- `flattened_history_keeps_mapped_sketches_hidden_in_source_order`
- `freecad_contents_matches_the_cli_report_without_writing_a_design`
- `freecad_f13a_keeps_its_helix_and_replays_at_the_recipe_volume`
- `freecad_periodic_spline_recipes_keep_their_history`
- `freecad_planning_matches_the_build_feature`
- `full_turn_endpoints_keep_only_distinct_instances`
- `helical_sweeps_keep_the_profile_axis_law_hand_and_operation`
- `helper_info_survives_mapping_and_replay_fallbacks`
- `historical_face_extrude_profiles_survive_fixture_edits`
- `history::sketch::tests::a_decoded_fusion_sketch_matches_its_golden_copy`
- `history::tests::fusion_unplaced_body_states_stop_with_a_specific_reason`
- `hole_thread_details_solidcraft_lacks_are_reported_not_blocking`
- `imported_thread_without_input_keeps_the_unproven_note`
- `later_body_mirrors_require_boolean_tools_to_be_retained`
- `later_patterns_can_select_a_whole_composite_mirror_result`
- `listed_concentric_profiles_with_a_thin_gap_are_one_annulus`
- `lofts_solidcraft_would_build_differently_flatten_the_history`
- `loops_that_share_part_of_an_edge_are_named_by_points`
- `low_memory_keeps_editable_history_unverified_and_the_original_shape_visible`
- `multi_side_tapers_require_052_and_preserve_travel`
- `narrow_resumes_after_it_is_killed_without_repeating_finished_trials`
- `narrow_survives_a_feature_that_crashes_or_hangs_the_converter`
- `native_parameters_do_not_change_a_fallback_without_mapped_sketches`
- `native_selections_resolve_one_even_odd_region`
- `new_split_paths_flatten_with_a_named_reason_below_the_release_window`
- `nonuniform_spline_constraints_follow_chain_endpoints_and_fixed_pieces`
- `nonuniform_spline_projected_copies_keep_every_control_point`
- `one_sided_extrude_draft_keeps_its_sign_in_both_directions`
- `one_sided_revolves_keep_selected_curves_and_a_sketch_axis`
- `overlapping_crossing_curves_keep_the_refusal`
- `partial_circular_patterns_include_both_ends`
- `partial_helices_keep_the_target_in_parts_and_assemblies`
- `partial_history_appearance_bindings_reach_the_visible_original`
- `partial_history_is_independent_of_the_native_source_format`
- `partial_history_is_not_required_to_keep_sketches_without_timeline_rows`
- `partial_history_keeps_a_sketch_without_a_timeline_row`
- `parts_inside_an_assembly_keep_their_own_body_and_face_colours`
- `parts_keep_their_histories_inside_an_assembly`
- `path_patterns_use_mapped_sketch_curves_and_arc_length_spacing`
- `pattern_refusals_identify_the_unrepresentable_option`
- `patterns_refuse_unnamed_bodies_and_excessive_rectangular_products`
- `placed_cylinders_and_cones_become_solidcraft_primitives`
- `projection_leaves_a_document_with_model_history_alone`
- `regular_explicit_pattern_locations_map_to_spacing_and_span`
- `revolve_construction_options_map_or_name_the_face_maker`
- `saved_wire_edges_keep_the_solid_bodys_original_name`
- `selecting_nested_loops_leaves_the_inner_one_a_hole`
- `shape_binder_source_plane_is_carried_in_the_attached_sketch`
- `sheet_extrudes_write_surface_features_only_for_new_targets`
- `solid_edge_hole_types_keep_their_resolved_dimensions`
- `solid_edge_holes_keep_metric_threads_and_refuse_unresolved_entries`
- `solid_edge_protrusions_and_cutouts_keep_through_all_extents`
- `solidcraft_region_centroids_are_refused_without_proven_interior_selections`
- `solver_only_sketch_relations_are_counted_without_flattening`
- `spatial_044_independent_sketches_survive_an_earlier_blocker`
- `spatial_holes_keep_their_entry_position_and_inward_direction`
- `spheres_and_tori_become_solidcraft_primitives`
- `split_face_history_refuses_old_targets_and_missing_input_geometry`
- `split_non_blind_extrudes_keep_one_source_outcome_and_each_draft`
- `split_pieces_that_cannot_be_told_apart_are_not_selected_later`
- `splitting_by_faces_of_the_final_model_is_refused_by_name`
- `static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations`
- `stored_geometry_alone_becomes_an_import_without_lost_history`
- `stored_geometry_keeps_the_features_after_it`
- `stored_geometry_without_bodies_is_refused_specifically`
- `surface_revolves_short_of_a_full_turn_map`
- `sweep_options_keep_their_units_and_result_mode`
- `tests::cadir_joint_families_and_independent_bounds_are_mapped`
- `tests::freecad_refusals_stop_the_prefix_and_keep_later_sketches`
- `tests::joints_core_left_out_are_reported_only_when_the_macro_cannot_build_them`
- `tests::partial_history_keeps_pad_and_sketch_beside_the_final_step`
- `tests::partial_prefix_uses_timeline_order_and_excludes_suppressed_features`
- `tests::shared_mapping_failure_keeps_later_sketches_but_no_later_solids`
- `tests::sketch_constraints_keep_their_evaluated_dimensions`
- `tests::synthetic_histories_match_macro_goldens`
- `through_all_cuts_accept_unique_generated_result_bodies`
- `through_all_cuts_require_a_body_before_the_cut_in_ordinal_order`
- `through_all_holes_drop_drill_points_on_every_target`
- `transition_geometry_unchanged_leaves_out_an_unmappable_cut_and_continues`
- `two_linear_stages_become_a_rectangular_pattern`
- `unchecked_topological_histories_keep_the_original_visible`
- `unresolved_revolve_does_not_take_extra_regions_needed_by_later_cuts_and_a_fillet`
- `unresolved_revolve_keeps_construction_and_reference_helpers`
- `unsupported_end_combinations_keep_specific_refusals`
- `used_datum_helpers_keep_the_resolved_dependent_sketch_and_replay`
- `used_point_reports_the_missing_dependent_placement`
- `vertical_axis_angles_use_a_fixed_construction_axis_and_keep_the_parameter`
- `virtual_relations_are_counted_and_inactive_or_disabled_relations_are_quiet`

### Native fallback hides typed operation (31)

- `feature_profiles_do_not_treat_reference_axes_as_profile_geometry`
- `feature_profiles_keep_original_geometry_for_targets_before_045`
- `feature_profiles_require_an_earlier_active_resolved_planar_sketch`
- `feature_profiles_still_compare_the_selected_area_with_the_source_cap`
- `feature_profiles_take_the_complete_bound_sketch_for_extrudes_and_revolves`
- `generated_combine_tools_require_a_single_declared_producer_result`
- `history::tests::component_copies_and_moves_in_the_timeline_stop_the_history`
- `history::tests::components_inserted_and_joints_made_in_the_timeline_stop_the_history`
- `history::tests::inventor_flat_patterns_stop_the_history`
- `history::tests::native_canvases_are_not_needed_and_history_continues`
- `history::tests::other_native_kinds_still_stop_the_history`
- `history::tests::the_first_unmapped_feature_names_the_reason`
- `native_loft_profiles_name_the_missing_section_geometry`
- `opening_the_spline_does_not_infer_a_hole`
- `selected_regions_resolve_their_shared_circle_before_choosing_points`
- `spatial_044_extrudes_require_a_planar_loop_and_source_proof`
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
- `whole_regions_keep_their_boundaries_beside_a_notch_another_consumer_selects`
- `whole_regions_keep_their_boundaries_beside_another_consumers_trimmed_regions`
- `wider_trimmed_annulus_with_merged_centres_is_inside_source_and_written_regions`

### Expected output missing (needs rerun after adapter fixes) (17)

- `edge_flanges_refuse_unproven_picks_and_unexpressible_options`
- `explicit_regions_keep_unused_layout_lines_out_of_their_holes`
- `freecad_cc0_negative_distance_replays_without_flattening`
- `loft_sections_in_one_sketch_keep_their_selected_regions`
- `narrow_finds_the_first_failing_feature_and_says_each_step`
- `proved_consumed_boolean_tools_keep_names_only_on_044`
- `spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency`
- `spatial_044_extrudes_use_host_measurements_without_profile_inference`
- `spatial_044_older_targets_keep_the_legacy_sketch_bytes`
- `split_face_history_does_not_guess_projection_or_tool_extension`
- `split_face_history_does_not_use_final_faces_or_native_tools`
- `topological_paths_prove_every_edge_and_refuse_ambiguous_or_split_bodies`
- `translated_attached_plates_keep_rectangular_and_concave_base_edges`
- `unproved_consumed_boolean_tools_remain_blocked_on_every_target`
- `unused_coordinate_system_does_not_flatten_a_pad`
- `used_subshape_binder_reports_missing_source_geometry`
- `whole_sketch_sheet_extrudes_keep_open_curves`

### Plane directions not normalized (9)

- `parallel_plane_ended_extrudes_use_free_to_object_points`
- `plane_ended_extrudes_follow_a_placed_sketch_normal`
- `plane_ended_extrudes_keep_start_offsets_and_two_sided_travel`
- `split_object_and_through_all_keep_their_ends_and_refuse_intersection`
- `split_object_ends_round_trip_like_one_symmetric_sweep`
- `testing::design::legacy::block_operand_tests::plane_and_unresolved_vertex_ends_use_typed_limits`
- `tests::common::legacy::block_operand_tests::plane_and_unresolved_vertex_ends_use_typed_limits`
- `two_sided_extrudes_reach_an_object_against_the_normal`
- `unsupported_plane_and_vertex_extrude_ends_name_the_blocker`

### Other operand schema mismatches (5)

- `face_selections_that_cannot_be_placed_stop_the_history`
- `flattened_history_leaves_out_a_sketch_that_does_not_map`
- `inventor_native_record_classes_explain_the_stop_without_guessing_sheet_metal`
- `resolved_loft_point_ends_become_sketch_points`
- `tests::unsupported_joint_families_and_fixed_limits_have_specific_notes`

### Repeated selection members (3)

- `drafts_require_selected_faces_on_the_target_body`
- `drafts_that_are_not_mapped_yet_are_refused_by_name`
- `shape_ended_extrudes_refuse_multiple_target_faces`

### Unread Boolean target schema (2)

- `design_history::tests::unread_join_targets_after_a_possible_body_are_refused_by_name`
- `design_history::tests::unread_join_targets_create_the_first_solid`

### Generated body labels not qualified (2)

- `testing::design::legacy::dress_up::generated_selection_tests::generated_bodies_are_picked_after_their_producer`
- `tests::common::legacy::dress_up::generated_selection_tests::generated_bodies_are_picked_after_their_producer`
