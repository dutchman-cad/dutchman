# sw5-charlie Windows failure triage

Scope: the 92 assigned rows from a91c32d7. No tests run in this lane.
The grouping and full panic extraction scripts are in `.lane/group.py`; extracted
panics (including assertion left/right values) are in `.lane/panics.txt`.
Those scratch artifacts are ignored by git. Counts below partition all 92 rows.

## Changes

- `design_history/body.rs`: share recognition of generated topology targets with
  extent and dress-up projection. Generated targets must name the requested kind.
- `design_history/extent.rs`: accept generated face targets for current extents and
  face-surface plane inputs. Preserve native target payloads in the current schema.
- `design_history/dress_up.rs`: accept generated face/body targets with resolved
  identities. Existing state membership, uniqueness, and input-anchor checks remain.
- `design_history/ops.rs`: encode the assigned historical extent unit fixture with a
  generated entity and a resolved face. Its historical-state expectations stay intact.
- `design_history/pattern.rs`: qualify producer/body identities in the generated
  seed fixture; encode the unread-body fixture as unread rather than feature picks.
  The seed identity assertions change only to track the qualified spelling; the
  producer ordering and refusal semantics remain the same.
- `design_history/tests.rs`: qualify the structural native fixture's bare tree-node
  kind. Namespace-independent structural behavior and expectations remain the same.
- Shared adapter change: `tests/common/legacy.rs`, only the native extent target
  encoding. No other shared adapter helper is changed.
- Add a typed generated-target regression covering matching and mismatched kinds.

The generated-target mismatch explains direct extent/draft refusals. An intermediate
adapter round trip can retain such a refusal as native, explaining subsequent
“source states only its own kind” failures in plane-extent fixtures. This causal
chain still needs CI confirmation. No success count is claimed without execution.
No geometry goldens or refusal expectations have been relaxed.

## Coverage and remaining work

### Other history, native rows, and reporting: 42 rows

2 addressed by the changes above, pending CI; 40 unresolved.

- Unresolved: `design_history::tests::refused_sheet_rule_keeps_its_reason_on_the_native_row` (tests.rs:158).
- Addressed, unverified: `design_history::tests::structural_native_nodes_project_without_a_refusal` (tests.rs:158).
- Unresolved: `directed_trimmed_revolves_select_the_interior_of_each_half_disc` (history.rs:6345).
- Unresolved: `edge_flanges_pick_their_own_input_edges_and_keep_dimensions` (history.rs:10590).
- Unresolved: `edge_flanges_refuse_bases_without_a_proven_rectangular_body` (history.rs:10727).
- Unresolved: `edge_flanges_refuse_unproven_picks_and_unexpressible_options` (history.rs:10683).
- Unresolved: `entry_recesses_write_flat_tips_only_for_new_targets` (history.rs:4093).
- Unresolved: `extrude_output_consumed_by_a_later_join_keeps_its_history_binding_and_replays` (history.rs:26435).
- Unresolved: `fixed_curves_hold_the_radius_and_ellipse_radius_dimensions_use_the_minor_radius` (history.rs:14031).
- Unresolved: `freecad_cc0_negative_distance_replays_without_flattening` (history.rs:18111).
- Unresolved: `freecad_contents_matches_the_cli_report_without_writing_a_design` (mcp.rs:299).
- Unresolved: `freecad_f13a_keeps_its_helix_and_replays_at_the_recipe_volume` (history.rs:3059).
- Unresolved: `freecad_planning_matches_the_build_feature` (preflight.rs:296).
- Unresolved: `generated_combine_tools_require_a_single_declared_producer_result` (history.rs:24029).
- Unresolved: `helper_info_survives_mapping_and_replay_fallbacks` (history.rs:18157).
- Unresolved: `hems_explain_the_form_or_dimension_that_cannot_be_expressed` (history.rs:10872).
- Unresolved: `historical_face_inputs_are_projected_from_stored_states` (history.rs:19565).
- Unresolved: `history::tests::component_copies_and_moves_in_the_timeline_stop_the_history` (mod.rs:4178).
- Unresolved: `history::tests::components_inserted_and_joints_made_in_the_timeline_stop_the_history` (mod.rs:4159).
- Unresolved: `history::tests::fusion_unplaced_body_states_stop_with_a_specific_reason` (mod.rs:4284).
- Unresolved: `history::tests::native_canvases_are_not_needed_and_history_continues` (mod.rs:4246).
- Unresolved: `history::tests::other_native_kinds_still_stop_the_history` (mod.rs:4350).
- Unresolved: `history::tests::the_first_unmapped_feature_names_the_reason` (mod.rs:4227).
- Unresolved: `holes_refuse_unproven_faces_and_unsupported_geometry` (history.rs:5398).
- Unresolved: `hole_thread_details_solidcraft_lacks_are_reported_not_blocking` (history.rs:5133).
- Unresolved: `inventor_native_record_classes_explain_the_stop_without_guessing_sheet_metal` (history.rs:27081).
- Unresolved: `later_body_mirrors_require_boolean_tools_to_be_retained` (history.rs:15545).
- Unresolved: `lofts_solidcraft_would_build_differently_flatten_the_history` (history.rs:207).
- Unresolved: `low_memory_keeps_editable_history_unverified_and_the_original_shape_visible` (cli.rs:3998).
- Unresolved: `narrow_finds_the_first_failing_feature_and_says_each_step` (cli.rs:3331).
- Unresolved: `narrow_resumes_after_it_is_killed_without_repeating_finished_trials` (cli.rs:3386).
- Unresolved: `narrow_survives_a_feature_that_crashes_or_hangs_the_converter` (cli.rs:3443).
- Unresolved: `new_split_paths_flatten_with_a_named_reason_below_the_release_window` (history.rs:15243).
- Addressed, unverified: `offset_face_body_binding_preserves_older_targets` (history.rs:19867).
- Unresolved: `partial_helices_keep_the_target_in_parts_and_assemblies` (history.rs:18825).
- Unresolved: `partial_history_appearance_bindings_reach_the_visible_original` (history.rs:18649).
- Unresolved: `partial_history_is_independent_of_the_native_source_format` (history.rs:19297).
- Unresolved: `parts_keep_their_histories_inside_an_assembly` (history.rs:7118).
- Unresolved: `pasted_copies_are_imported_where_the_paste_stands_in_the_timeline` (history.rs:9509).
- Unresolved: `placed_cylinders_and_cones_become_solidcraft_primitives` (history.rs:8837).
- Unresolved: `pointed_to_face_holes_still_require_a_proven_earlier_cap` (history.rs:4372).
- Unresolved: `projection_leaves_a_document_with_model_history_alone` (history.rs:22490).

### Profiles and sketches: 25 rows

0 addressed by the changes above, pending CI; 25 unresolved.

- Unresolved: `design_history::tests::only_a_group_of_sketches_inside_a_timeline_is_projected` (tests.rs:713).
- Unresolved: `explicit_regions_keep_unused_layout_lines_out_of_their_holes` (history.rs:6864).
- Unresolved: `feature_profiles_do_not_treat_reference_axes_as_profile_geometry` (history.rs:25255).
- Unresolved: `feature_profiles_keep_original_geometry_for_targets_before_045` (history.rs:25201).
- Unresolved: `feature_profiles_require_an_earlier_active_resolved_planar_sketch` (history.rs:25147).
- Unresolved: `feature_profiles_still_compare_the_selected_area_with_the_source_cap` (history.rs:25180).
- Unresolved: `flattened_history_keeps_mapped_sketches_hidden_in_source_order` (history.rs:2182).
- Unresolved: `flattened_history_leaves_out_a_sketch_that_does_not_map` (history.rs:2229).
- Unresolved: `freecad_periodic_spline_recipes_keep_their_history` (history.rs:8198).
- Unresolved: `helical_sweeps_keep_the_profile_axis_law_hand_and_operation` (history.rs:2988).
- Unresolved: `historical_face_extrude_profiles_survive_fixture_edits` (history.rs:19606).
- Unresolved: `history::sketch::tests::a_decoded_fusion_sketch_matches_its_golden_copy` (sketch.rs:2587).
- Unresolved: `listed_concentric_profiles_with_a_thin_gap_are_one_annulus` (history.rs:6789).
- Unresolved: `loft_sections_in_one_sketch_keep_their_selected_regions` (history.rs:1313).
- Unresolved: `loops_that_share_part_of_an_edge_are_named_by_points` (history.rs:6483).
- Unresolved: `native_loft_profiles_name_the_missing_section_geometry` (history.rs:27044).
- Unresolved: `native_parameters_do_not_change_a_fallback_without_mapped_sketches` (history.rs:20509).
- Unresolved: `native_selections_resolve_one_even_odd_region` (history.rs:6749).
- Unresolved: `nonuniform_spline_constraints_follow_chain_endpoints_and_fixed_pieces` (history.rs:8359).
- Unresolved: `nonuniform_spline_projected_copies_keep_every_control_point` (history.rs:8403).
- Unresolved: `one_sided_revolves_keep_selected_curves_and_a_sketch_axis` (history.rs:3249).
- Unresolved: `opening_the_spline_does_not_infer_a_hole` (history.rs:8601).
- Unresolved: `overlapping_crossing_curves_keep_the_refusal` (history.rs:2156).
- Unresolved: `partial_history_is_not_required_to_keep_sketches_without_timeline_rows` (history.rs:18933).
- Unresolved: `partial_history_keeps_a_sketch_without_a_timeline_row` (history.rs:18243).

### Extent selections: 10 rows

10 addressed by the changes above, pending CI; 0 unresolved.

- Addressed, unverified: `design_history::ops::face_extent_tests::face_origins_and_limits_preserve_historical_operands` (ops.rs:1004).
- Addressed, unverified: `face_selections_that_cannot_be_placed_stop_the_history` (history.rs:13594).
- Addressed, unverified: `nonplanar_extent_starts_keep_a_named_reason` (history.rs:12911).
- Addressed, unverified: `parallel_plane_ended_extrudes_use_free_to_object_points` (history.rs:11766).
- Addressed, unverified: `planar_circular_and_mixed_boundaries_supply_extent_picks` (history.rs:12728).
- Addressed, unverified: `plane_ended_extrudes_after_bodies_end_at_a_blind_distance` (history.rs:13014).
- Addressed, unverified: `plane_ended_extrudes_after_bodies_end_on_a_face_surface` (history.rs:12958).
- Addressed, unverified: `plane_ended_extrudes_after_bodies_name_the_release_for_older_targets` (history.rs:13104).
- Addressed, unverified: `plane_ended_extrudes_after_bodies_refuse_a_plane_behind_the_start` (history.rs:13087).
- Addressed, unverified: `plane_started_extrudes_start_at_the_plane_offset` (history.rs:12989).

### Patterns: 10 rows

2 addressed by the changes above, pending CI; 8 unresolved.

- Addressed, unverified: `design_history::pattern::generated_seed_tests::generated_body_seeds_keep_the_producer_state_and_dependency` (pattern.rs:1019).
- Addressed, unverified: `design_history::pattern::tests::seeds_the_mapper_cannot_repeat_are_stated_for_it_to_refuse` (pattern.rs:945).
- Unresolved: `design_history::sheet::tests::options_rules_and_fixed_flat_patterns_are_not_silently_dropped` (tests.rs:97).
- Unresolved: `full_turn_endpoints_keep_only_distinct_instances` (history.rs:7464).
- Unresolved: `history::tests::inventor_flat_patterns_stop_the_history` (mod.rs:4325).
- Unresolved: `later_patterns_can_select_a_whole_composite_mirror_result` (history.rs:7680).
- Unresolved: `partial_circular_patterns_include_both_ends` (history.rs:8087).
- Unresolved: `path_patterns_use_mapped_sketch_curves_and_arc_length_spacing` (history.rs:7886).
- Unresolved: `pattern_refusals_identify_the_unrepresentable_option` (history.rs:7953).
- Unresolved: `patterns_refuse_unnamed_bodies_and_excessive_rectangular_products` (history.rs:8018).

### Drafts and tapers: 5 rows

2 addressed by the changes above, pending CI; 3 unresolved.

- Unresolved: `drafted_same_side_spans_keep_their_refusal_on_052` (history.rs:26244).
- Addressed, unverified: `drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason` (history.rs:26833).
- Addressed, unverified: `drafts_that_are_not_mapped_yet_are_refused_by_name` (history.rs:26787).
- Unresolved: `multi_side_tapers_require_052_and_preserve_travel` (history.rs:26211).
- Unresolved: `one_sided_extrude_draft_keeps_its_sign_in_both_directions` (history.rs:11711).

## Validation

- `cargo fmt --all`: passed after correcting formatting reported by the first check.
- No builds or tests run, as explicitly required by the brief.
- Still required: targeted core design-history and SolidCraft history tests on CI,
  plus the remaining assigned CLI, MCP, and preflight tests. All addressed rows need
  rerunning; unresolved rows need further implementation and diagnosis. This change
  does not complete the entire 92-row repair.
