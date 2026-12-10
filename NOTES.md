# Switch CI lane A

No cargo command was run, as required by the job. These are source-level fixes,
not a claim that the assigned 88 tests now pass. The remaining failures below
are unresolved; a CI run is needed to distinguish additional failures hidden
by the original fixture panics.

## Causes addressed

A. `ir_wire::from_value` stripped planar projection arenas but left the spatial
projection arenas behind. Strip all three spatial arenas from `model`, leaving
`design` intact. This repairs the JSON round-trip boundary used by design-history,
assembly, and parameter-evidence tests. Added
`ir_wire::tests::spatial_projection_rows_are_not_document_arenas`.

B. FreeCAD and SolidWorks synthetic fixtures authored history in removed model
fields and then used the document reader, which deliberately strips those fields.
Use the existing shared test-only design builder to state that history in the
design layer before reading the document. Each test marked B below is a fixture
rewrite through the projection for the same existing macro/report outcome;
no assertion or golden was weakened or changed. This does not implement the
legacy builder's missing sketch-constraint translation.

C. The joint fixture represented a root connector as an external native occurrence.
State the root as an empty occurrence path, and project that path as the current
design root. Absent angular bounds are omitted rather than emitted as null
literals. Added `joints::tests::an_empty_occurrence_path_names_the_design_root`
and `test_products::joints::tests::absent_limit_bounds_are_not_null_literals`.
These fixes also benefit tests outside this lane using the shared joint recipe.

D. The sweep selection test supplied bare string targets, while the projection
requires typed sketch targets. Supply typed targets while keeping its success
and refusal assertions.

## Outstanding causes

Native FreeCAD helper projection and CLI/MCP/preflight history reporting, Fusion
sketch constraints, and several assembly history/placement semantics remain
unresolved. The fixture translator used by B explicitly does not translate sketch
constraints; the evaluated-dimension tests still need that implementation.
Nested and inserted-design connector lookup is not repaired by the root fix.
A fixes the initial decode panic in the tests listed below, but their remaining
behavior has not been exercised. B and C likewise need runtime confirmation.

## Assigned tests

The following inventory covers every row of the supplied lane-a.tsv. "Pending"
means the failure was inspected but no complete fix is claimed.

| Binary | Test | Source-level coverage / remaining work |
| --- | --- | --- |
| dutchman-core | `assembly::tests::a_component_holding_others_converts_wherever_it_is_placed` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_contained_pose_keeps_its_child_while_an_unposed_sibling_can_move` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::a_copy_held_by_its_own_joint_is_not_held_again_through_a_part_inside_it` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_design_inserted_into_this_one_is_placed_and_joined_as_a_whole` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::a_folded_fusion_root_keeps_the_history_no_component_owns` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_frame_named_through_its_container_is_moved_into_the_part_it_is_on` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_grounded_nested_occurrence_keeps_its_world_placement` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_holder_a_joint_moves_carries_the_parts_the_file_poses_inside_it` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::a_joint_picking_an_inserted_containers_child_keeps_its_source_world_pose` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::a_joint_to_a_part_of_a_holder_leaves_the_parts_nothing_binds_to_it` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::a_native_selection_of_the_same_sketch_does_not_stop_the_instance_check` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_nested_occurrence_named_by_its_key_alone_is_found_inside_its_container` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_part_placed_inside_an_occurrence_stays_when_a_later_joint_moves_the_occurrence` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::a_repeated_component_carries_a_sketch_at_the_only_fitting_instance` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_repeated_component_checks_every_curve_for_a_whole_sketch_selection` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_repeated_component_uses_region_boundaries_to_place_a_sketch` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::a_sketch_another_component_builds_is_carried_in_at_its_place` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::an_offset_joint_is_rechecked_after_outer_joints_place_its_parts` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::an_outer_joint_places_an_unposed_holder_with_its_internal_joint` | C: null bounds omitted; assertions need CI |
| dutchman-core | `assembly::tests::an_unknown_scope_does_not_seed_root_owned_history` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::compact_component_rows_keep_headers_history_placements_and_arena_order` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::each_components_own_history_comes_with_the_component` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::fixed_joints_join_the_placements_they_name` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::historical_face_metadata_carries_the_sketch_and_preserves_the_face_fallback` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::joint_offsets_close_on_the_second_connector_for_each_frame_sense` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::joints_solve_in_timeline_order_not_id_order` | C: null bounds omitted; assertions need CI |
| dutchman-core | `assembly::tests::joints_that_place_the_parts_of_a_holder_apart_do_not_move_the_holder` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::parallel_slices_keep_parts_names_histories_and_tree_order_identical` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::parts_the_file_poses_move_with_a_holder_through_two_levels_of_nesting` | C: root connectors fixed; inserted/nested connector lookup remains unresolved |
| dutchman-core | `assembly::tests::revolute_limits_are_kept_and_a_one_sided_one_is_left_out` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `assembly::tests::root_owned_history_goes_only_to_the_loose_body_part_when_it_exists` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `assembly::tests::root_pose_evidence_survives_another_joint_picking_its_sibling` | Pending: original behavioral failure remains unresolved |
| dutchman-core | `design_history::states::tests::a_body_only_a_stored_state_holds_is_the_one_its_feature_made` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::states::tests::a_body_the_state_before_a_feature_holds_and_after_it_does_not_is_consumed_by_it` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::states::tests::no_stored_state_means_no_history_body` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::states::tests::the_earlier_state_of_a_body_the_final_geometry_still_holds_is_kept_only_when_it_differs` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::states::tests::the_input_topology_of_a_feature_is_the_state_stored_before_it` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::sweep::tests::projects_source_operands_and_refuses_unknown_options` | D: typed selection fixture fixed; assertions need CI |
| dutchman-core | `design_history::tests::a_component_that_has_no_history_of_its_own_does_not_stop_the_others` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::a_scope_that_spans_components_gives_each_feature_the_component_it_states` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::a_sketch_another_component_builds_is_read_where_it_is_built` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::an_extent_the_design_leaves_silent_is_refused_with_its_reason` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::an_operand_not_projected_yet_is_refused_not_guessed` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::an_unordered_group_at_the_root_projects_its_features_in_listed_order` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::an_unordered_group_that_is_not_the_root_is_still_declined` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::components_that_use_each_others_sketches_are_declined_by_name` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::each_component_projects_its_own_history_under_its_definition` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::the_timeline_orders_the_rows_not_the_arena` | A: decode boundary fixed; assertions need CI |
| dutchman-core | `design_history::tests::what_the_design_leaves_silent_is_written_as_unresolved_not_as_a_value` | A: decode boundary fixed; assertions need CI |
| dutchman-freecad | `tests::a_dimension_named_by_a_parameter_gets_the_parameters_value` | B: fixture rebuilt through design projection; assertions need CI; sketch constraint translation remains unresolved |
| dutchman-freecad | `tests::a_join_after_several_bodies_is_placed_by_the_macro` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::a_part_with_several_bodies_opens_a_body_for_each_new_body_feature` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::assembly_occurrences_keep_nested_placements_and_independent_bodies` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::cadir_joint_families_and_independent_bounds_are_mapped` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::cadir_supplements_keep_the_converted_frame_sense` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::freecad_refusals_stop_the_prefix_and_keep_later_sketches` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::hostile_names_are_data_only` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::import_only_and_unmapped_features_keep_step_and_report_each_feature` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::import_only_does_not_keep_a_partial_prefix` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::joint_attachment_offsets_grounding_and_operand_refusals_are_explicit` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::joints_core_left_out_are_reported_only_when_the_macro_cannot_build_them` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::partial_history_keeps_pad_and_sketch_beside_the_final_step` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::partial_prefix_uses_timeline_order_and_excludes_suppressed_features` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::shared_mapping_failure_keeps_later_sketches_but_no_later_solids` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::sketch_constraints_keep_their_evaluated_dimensions` | B: fixture rebuilt through design projection; assertions need CI; sketch constraint translation remains unresolved |
| dutchman-freecad | `tests::synthetic_histories_match_macro_goldens` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-freecad | `tests::unsupported_joint_families_and_fixed_limits_have_specific_notes` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-solidcraft | `history::sketch::tests::a_decoded_fusion_sketch_matches_its_golden_copy` | Pending: original behavioral failure remains unresolved |
| dutchman-solidcraft | `verify::evidence::tests::omitted_or_unmatched_parameters_are_not_checked` | A: decode boundary fixed; assertions need CI |
| dutchman-solidcraft | `verify::evidence::tests::parameters_without_comparable_mapped_values_do_not_request_replay` | A: decode boundary fixed; assertions need CI |
| dutchman-solidcraft | `verify::evidence::tests::renamed_parameter_identity_is_retained_without_checking_its_value` | A: decode boundary fixed; assertions need CI |
| dutchman-solidcraft::helpers | `a_point_used_by_a_resolved_coordinate_system_keeps_history` | Pending: original behavioral failure remains unresolved |
| dutchman-solidcraft::helpers | `shape_binder_source_plane_is_carried_in_the_attached_sketch` | Pending: original behavioral failure remains unresolved |
| dutchman-solidcraft::helpers | `unused_coordinate_system_does_not_flatten_a_pad` | Pending: original behavioral failure remains unresolved |
| dutchman-solidcraft::helpers | `used_point_reports_the_missing_dependent_placement` | Pending: original behavioral failure remains unresolved |
| dutchman-solidcraft::helpers | `used_subshape_binder_reports_missing_source_geometry` | Pending: original behavioral failure remains unresolved |
| dutchman-solidworks | `tests::cadir_sketches_on_xz_and_yz_reach_the_macro` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-solidworks | `tests::full_and_symmetric_cadir_revolves_reach_the_macro` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-solidworks | `tests::symmetric_and_two_sided_cadir_extrusions_reach_the_macro` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-solidworks | `tests::synthetic_histories_match_macro_goldens` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman-solidworks | `tests::unmapped_history_two_bodies_and_assemblies_are_refused` | B: fixture rebuilt through design projection; assertions need CI |
| dutchman::cli | `an_unchecked_partial_history_names_no_verify_only_when_it_was_passed` | Pending: original behavioral failure remains unresolved |
| dutchman::cli | `low_memory_keeps_editable_history_unverified_and_the_original_shape_visible` | Pending: original behavioral failure remains unresolved |
| dutchman::cli | `narrow_finds_the_first_failing_feature_and_says_each_step` | Pending: original behavioral failure remains unresolved |
| dutchman::cli | `narrow_resumes_after_it_is_killed_without_repeating_finished_trials` | Pending: original behavioral failure remains unresolved |
| dutchman::cli | `narrow_survives_a_feature_that_crashes_or_hangs_the_converter` | Pending: original behavioral failure remains unresolved |
| dutchman::mcp | `freecad_contents_matches_the_cli_report_without_writing_a_design` | Pending: original behavioral failure remains unresolved |
| dutchman::preflight | `freecad_planning_matches_the_build_feature` | Pending: original behavioral failure remains unresolved |

## Checks

- Formatting: passed using `/var/home/ray/.cargo/bin/rustfmt --edition 2021 --config skip_children=true` on changed Rust files.
- `git diff --check`: passed.
- `python3 scripts/changelog.py check`: passed.
- Cargo build, clippy, and tests: not run, per the job's explicit prohibition.
- All 88 assigned tests and the three new regressions still require GitHub CI.
- The 0.18.2 round trip remains untested; no writer version gates changed.
