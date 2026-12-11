# Round 6: captured faces

## Face deserialization cluster

The shared synthetic input-state translator in `crates/dutchman-solidcraft/tests/common/legacy_states.rs` added `{"kind":"face","id":...}` to `Topology.shells[].members`. The pinned cadmpeg schema accepts only `wire_edge`, `free_vertex`, and `subd` members. A face already identifies its shell through `Face.shell`, which the translator also writes and Dutchman uses for ownership. This is a fixture builder error, not missing native decoder support; no production decoder or enum needs widening.

Remove the duplicate face member while retaining the face, surface, loops, shell and body ownership. Update the focused regression to check Face.shell, empty non-face members, and typed Topology and Evaluation deserialization. Wire-edge members remain unchanged.

All 101 assigned failures (98 history tests and three shared helper tests compiled into integration targets) should pass the former deserialization point. Later independent failures remain possible; this lane does not change blend or edge-pick behavior.

## Clippy cluster

`unordered_snapshots_import_bodies_and_keep_reference_sketches` passed `&mut model.ir` to the read-only `design_history::project`. Pass `&model.ir`; the earlier assignment still requires the mutable model binding.

## Validation

No cargo commands or builds run, as required by the brief. `git diff --check` and `python3 scripts/changelog.py check` both passed. CI still needs to run the focused captured-face helper regression, the assigned history tests, and clippy. No buildq job was started.

## Assigned tests expected to pass the face deserialization point

- `history.rs:15101` — `a_body_split_by_a_flat_face_splits_along_its_plane`
- `history.rs:15163` — `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane`
- `history.rs:15163` — `a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane`
- `history.rs:15630` — `a_chord_length_fillet_maps_to_solidcraft_s_chord_style`
- `history.rs:4536` — `a_directed_oblique_hole_on_a_historical_cylinder_keeps_its_axis`
- `history.rs:15630` — `a_distance_angle_chamfer_requires_perpendicular_input_faces`
- `history.rs:19566` — `a_face_extrude_reapplied_to_a_base_body_stored_as_the_design_ends_is_refused`
- `history.rs:19566` — `a_face_moved_along_its_normal_becomes_an_offset_face_at_a_point_inside_it`
- `history.rs:15630` — `a_fillet_of_tangency_weight_one_maps_as_a_circular_fillet`
- `history.rs:15630` — `a_fillet_remains_mapped_when_standing_up`
- `history.rs:26664` — `a_fixed_plane_draft_pulls_along_its_neutral_faces_outward_normal`
- `history.rs:26664` — `a_flipped_draft_pulls_against_its_neutral_face_and_writes_the_angles_size`
- `history.rs:19566` — `a_historical_face_extrude_without_a_replay_waits_for_one`
- `history.rs:19566` — `a_historical_face_is_deleted_by_a_point_inside_it`
- `history.rs:19566` — `a_historical_face_without_edge_geometry_is_refused_for_that_reason`
- `history.rs:4536` — `a_hole_on_a_face_the_box_primitive_lacks_still_refuses`
- `history.rs:4536` — `a_hole_on_a_historical_plane_is_proven_against_the_cap_it_drills_into`
- `history.rs:4536` — `a_hole_on_a_historical_plane_the_cube_never_had_is_refused`
- `history.rs:4536` — `a_hole_on_the_face_of_a_box_primitive_maps`
- `history.rs:4536` — `a_hole_that_is_not_along_a_radius_of_its_historical_cylinder_says_so`
- `history.rs:15630` — `a_host_evaluator_proves_a_blend_and_verifies_the_fixture`
- `history.rs:19566` — `a_loft_section_of_several_faces_is_refused`
- `history.rs:19566` — `a_loft_section_that_is_a_historical_face_waits_for_the_replay_that_proves_it`
- `history.rs:26664` — `a_mirror_of_a_draft_is_refused_by_name`
- `history.rs:15630` — `a_missing_recipe_imports_its_stored_result_and_a_later_fillet_maps`
- `history.rs:15630` — `a_missing_recipe_uses_final_geometry_only_without_later_body_changes`
- `history.rs:19566` — `a_native_face_deletion_is_refused_for_its_selection`
- `history.rs:19566` — `a_one_sided_partial_revolve_of_a_face_across_its_axis_is_refused`
- `history.rs:10964` — `a_plate_attached_along_two_edges_is_one_flange_on_both`
- `history.rs:10964` — `a_plate_starting_at_the_outer_face_is_the_same_edge_flange`
- `history.rs:15630` — `a_prefix_inside_the_source_shape_is_not_kept_when_only_a_blend_follows`
- `history.rs:15630` — `a_prefix_that_holds_the_source_shape_stays_when_only_a_blend_follows`
- `history.rs:4536` — `a_radial_hole_on_a_historical_cylinder_starts_where_its_placement_says`
- `history.rs:15630` — `a_replay_that_runs_out_of_time_refuses_the_blend`
- `history.rs:19566` — `a_revolve_of_a_historical_face_waits_for_the_replay_that_proves_the_face`
- `history.rs:15630` — `a_sketchless_extrude_whose_body_a_later_fillet_changes_says_why_it_stops`
- `history.rs:15101` — `a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason`
- `history.rs:15163` — `a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason`
- `history.rs:19566` — `a_split_face_that_cannot_be_mapped_is_left_out_and_the_history_continues`
- `history.rs:19566` — `a_stepped_shape_target_keeps_a_named_stop`
- `history.rs:15630` — `a_stored_result_reports_an_external_profile_only_for_the_affected_feature`
- `history.rs:10964` — `an_attached_plate_and_its_bend_become_one_edge_flange`
- `history.rs:10964` — `an_attached_plate_that_is_not_a_plain_edge_flange_is_refused`
- `history.rs:15630` — `arc_angle_chamfers_keep_older_targets`
- `history.rs:10964` — `attached_plates_accept_explicit_single_base_profile_selections`
- `history.rs:10964` — `attached_plates_name_base_profiles_that_cannot_be_proven`
- `history.rs:10964` — `attached_plates_name_curved_base_profiles_and_thickness_edge_picks`
- `history.rs:10964` — `attached_plates_refuse_unproven_nonrectangular_base_picks`
- `history.rs:10964` — `attached_plates_use_the_actual_concave_base_edge_on_either_face_and_winding`
- `history.rs:15630` — `blends_keep_multiple_picks_and_groups_and_refuse_repeated_geometry_and_weights`
- `history.rs:17434` — `blends_on_a_full_circle_need_the_circle_its_faces_and_the_source_cut`
- `history.rs:15630` — `blends_refuse_missing_foreign_or_ambiguous_input_geometry`
- `history.rs:15630` — `blends_refuse_unsupported_dimensions`
- `history.rs:15630` — `blends_refuse_unsupported_dimensions_and_unordered_reference_faces`
- `history.rs:15630` — `blends_select_symmetric_edges_by_their_own_input_geometry`
- `history.rs:15630` — `blends_without_a_solidcraft_to_replay_the_history_are_refused`
- `history.rs:15630` — `checkpoint_backoff_still_rejects_a_prefix_inside_the_final_shape`
- `legacy_states.rs:431` — `common::legacy::states::tests::captured_faces_are_members_of_their_owning_shell`
- `history.rs:4536` — `curved_hole_entries_keep_older_targets_open_with_a_named_blocker`
- `history.rs:4536` — `curved_hole_entries_require_replay_even_when_the_plane_is_known`
- `history.rs:4536` — `curved_hole_placements_outside_the_face_or_inside_its_existing_hole_are_refused`
- `history.rs:26664` — `cylindrical_drafts_select_the_wall_and_write_both_taper_directions`
- `history.rs:26664` — `drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason`
- `history.rs:26664` — `drafts_require_selected_faces_on_the_target_body`
- `history.rs:26664` — `drafts_that_are_not_mapped_yet_are_refused_by_name`
- `history.rs:10592` — `edge_flanges_pick_their_own_input_edges_and_keep_dimensions`
- `history.rs:10592` — `edge_flanges_refuse_bases_without_a_proven_rectangular_body`
- `history.rs:10592` — `edge_flanges_refuse_unproven_picks_and_unexpressible_options`
- `history.rs:19566` — `face_extrudes_start_on_their_own_proven_profile_face`
- `history.rs:19566` — `historical_face_extrude_profiles_survive_fixture_edits`
- `history.rs:19566` — `historical_face_inputs_are_projected_from_stored_states`
- `history.rs:15630` — `missing_recipes_without_a_stored_result_and_cuts_still_stop`
- `history.rs:15630` — `multibody_blends_keep_unsupported_dimensions_refused`
- `history.rs:15101` — `new_split_paths_flatten_with_a_named_reason_below_the_release_window`
- `history.rs:19566` — `offset_face_body_binding_preserves_older_targets`
- `history.rs:19566` — `offset_faces_count_live_bodies_instead_of_source_aliases`
- `history.rs:19566` — `offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input`
- `history.rs:19566` — `offset_faces_refuse_faces_of_several_bodies_or_without_an_owner`
- `history.rs:19566` — `offset_faces_refuse_input_topology_without_unique_body_ownership`
- `history.rs:15630` — `opaque_generated_edge_identities_are_supported_cadir_but_need_source_geometry`
- `history.rs:12961` — `plane_ended_extrudes_after_bodies_end_on_a_face_surface`
- `history.rs:19566` — `rotated_and_slid_faces_are_refused_for_their_motion`
- `history.rs:19566` — `shells_map_historical_input_faces_and_signed_direction`
- `history.rs:19566` — `shells_require_their_own_historical_input_faces`
- `history.rs:19566` — `slanted_face_starts_and_ends_map_only_on_supported_targets`
- `history.rs:19566` — `split_face_history_does_not_guess_projection_or_tool_extension`
- `history.rs:19566` — `split_face_history_does_not_use_final_faces_or_native_tools`
- `history.rs:19566` — `split_face_history_maps_a_datum_plane_and_preserves_volume`
- `history.rs:19566` — `split_face_history_maps_flat_tool_faces_to_their_plane`
- `history.rs:19566` — `split_face_history_refuses_old_targets_and_missing_input_geometry`
- `history.rs:19566` — `split_face_history_refuses_tool_faces_it_cannot_extend_to_one_plane`
- `history.rs:19566` — `split_face_history_refuses_unresolved_tool_faces_and_unextended_tools`
- `legacy_states.rs:431` — `testing::design::legacy::states::tests::captured_faces_are_members_of_their_owning_shell`
- `legacy_states.rs:431` — `tests::common::legacy::states::tests::captured_faces_are_members_of_their_owning_shell`
- `history.rs:19566` — `through_next_extrudes_keep_fixture_geometry_without_input_faces`
- `history.rs:19566` — `through_next_extrudes_require_input_geometry_and_result_replay`
- `history.rs:19566` — `transform_faces_require_a_replay_proof`
- `history.rs:10964` — `translated_attached_plates_keep_rectangular_and_concave_base_edges`
- `history.rs:17117` — `unequal_chamfers_need_their_face_on_the_source_body_and_in_solidcraft`
- `history.rs:15630` — `variable_fillet_generated_edge_without_radius_origin_keeps_source_geometry`
- `history.rs:15630` — `variable_fillet_without_radius_origin_keeps_source_geometry`
