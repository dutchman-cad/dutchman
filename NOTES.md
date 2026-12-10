# Assigned switch failures

Status: partial repair, not a claim that the 132 assigned failures pass. No Cargo
commands were run, as required by the job. GitHub CI must compile and test these changes.
No existing assertions, golden files, or tests were removed or weakened.

## Changes

- `tests/common/legacy.rs`: retain original design features, scopes, containers,
  sketches, entities, and parameters when their projected model arena is unchanged.
  Geometry-only edits previously rebuilt all those records through a partial adapter,
  discarding operands the adapter cannot represent. Coverage includes history tests
  that rename/hide bodies or modify geometry after constructing history, and assembly
  fixtures that repeatedly edit placements. Added a regression checking a geometry
  edit preserves design records.
- The same adapter now creates design feature owners for reference sketches without
  a timeline carrier, using product-definition ownership when stated. Covers
  `an_assemblys_own_sketches_are_kept_hidden_in_the_design`,
  `a_sketch_a_component_owns_is_written_once_under_it_and_the_rest_stay_at_the_root`,
  `a_sketch_of_a_component_without_bodies_sits_under_that_component`, and the reference
  sketch choice tests. Constraints remain a separate unresolved cause.
- Parameter positions now follow the legacy arena's order rather than assigning
  duplicate zero positions. Covers parameter-only fixtures and fixtures with several
  unowned parameters. Parameter expression tokenization and dimensional bindings
  still need implementation.
- `test_products/joints.rs`: replace existing joint features and timeline memberships
  when ingesting an edited joint view. Previously every fixture round trip appended
  duplicate feature IDs. Accept matrix-wrapped frames and both grounded operand
  layouts. Added an idempotence regression.
- `joints.rs`: project an unqualified connector pick as a frame in the owning root,
  rather than refusing it as an external component. The fixture builder now states
  root picks without an occurrence context. Added a regression preserving a translated
  root frame. Covers fixed, revolute, slider, offset, grounded, and moved-placement
  assembly cases; ordering/grounding expectations still require CI confirmation.

No legacy-only test was rewritten. These repairs preserve the existing user-visible
expectations through actual design records and projection.

## Checks

- Explicit-path rustfmt on all four modified Rust files: passed.
- rustfmt `--check` on those files: passed.
- Initial `rustfmt` lookup on PATH: unavailable; retried using the installed binary.
- Changelog check: initially rejected the heading; corrected to `### Assemblies`
  and reran successfully.
- Cargo build, clippy, history, assembly, topological_edges, and 0.18.2 round trips:
  not run (the brief prohibits Cargo on this machine).

## Remaining work and failure inventory

The initial fixture conversion still drops sketch constraints, profile loop choices,
output body identities, and some operation kinds. Those are real remaining blockers,
not tests that can be relaxed. In particular the cube golden still needs its original
constraints, selected loop, body name, appearance, and parameter order restored. Native
placeholders for block/sweep fixtures still block topological-edge tests. Face-ended
extrudes, conics, inferred profiles, and parameter bindings also need typed fixture
conversion/projection work. These changes do not resolve those causes.

The supplied nextest failure details were extracted to the ignored
`.lane/assigned-failure-details.log` for local review. The table below includes every
assigned test and its original panic; grouping is by the observable symptom and does
not imply a verified diagnosis or passing status.

### Assembly ownership, joints, and appearance

| Test | Original failure |
| --- | --- |
| `assembly::a_grounded_joint_fixes_its_occurrence_and_keeps_the_revolute_joint` | called `Option::unwrap()` on a `None` value  |
| `assembly::a_joined_part_is_placed_where_its_joint_puts_it_not_where_it_was_stored` | called `Result::unwrap()` on an `Err` value: "resolved: invalid type: null, expected f64 at line 1 column 1982"  |
| `assembly::a_sketch_a_component_owns_is_written_once_under_it_and_the_rest_stay_at_the_root` | called `Option::unwrap()` on a `None` value  |
| `assembly::a_sketch_of_a_component_without_bodies_sits_under_that_component` | assertion `left == right` failed: []  |
| `assembly::an_assembly_parts_unverified_history_can_be_kept_hidden_beside_its_original` | called `Option::unwrap()` on a `None` value  |
| `assembly::an_assemblys_own_sketches_are_kept_hidden_in_the_design` | assertion `left == right` failed: the unresolved one is left out  |
| `assembly::an_unwritable_sibling_keeps_the_written_bodys_appearance` | assertion failed: looks.contains_key(if stored { "Stored solid" } else { "Block" })  |
| `assembly::each_parts_history_is_reported` | assertion `left == right` failed  |
| `assembly::fixed_joints_become_rigid_joints_that_hold_the_parts_as_placed` | assertion `left == right` failed  |
| `assembly::folders_keep_mapped_history_and_its_suppressed_original` | assertion `left == right` failed  |
| `assembly::joint_offsets_keep_the_written_snaps_closed` | called `Result::unwrap()` on an `Err` value: "resolved: invalid type: null, expected f64 at line 1 column 1982"  |
| `assembly::joints_tied_to_nothing_ground_one_part_and_keep_their_frame_sense` | index out of bounds: the len is 0 but the index is 0  |
| `assembly::reference_sketch_choice_applies_to_single_parts_and_component_parts` | assertion `left == right` failed: assembly=false, history=false  |
| `assembly::reflection_flattens_only_the_mirrored_definitions_history` | assertion failed: report.losses().iter().any(\|n\|  |
| `assembly::revolute_and_slider_joints_are_written_with_their_motion` | assertion `left == right` failed  |
| `assembly::root_bodies_and_sketches_share_a_folder_only_when_contiguous` | assertion `left == right` failed  |
| `assembly::root_features_get_a_unique_folder_and_joints_stay_out` | called `Option::unwrap()` on a `None` value  |
| `assembly::saved_wire_edges_keep_the_solid_bodys_original_name` | assertion failed: doc["appearances"]["bodies"].get(expected).is_some()  |
| `assembly::sketch_and_joint_choices_leave_only_geometry_at_stored_placements` | assertion failed: doc["features"].as_array().unwrap().iter().any(\|f\| f["type"] == "sketch")  |

### Body outputs, names, visibility, and provenance

| Test | Original failure |
| --- | --- |
| `history::a_body_the_source_hides_stays_hidden_when_the_history_rebuilds_it` | assertion `left == right` failed: {"features":[{"id":1,"name":"Base sketch","plane":{"name":"XY","type":"origin"},"sketch":{"constraints":[],"curves":[{"a":1,"b":2,"construction":false,"id":"l1","type":"line"},{"a":2,"b"… |
| `history::a_body_the_source_leaves_unnamed_gets_a_name_later_features_can_target` | assertion `left == right` failed: 2 of 2 features rebuilt; unverified: verification turned off  |
| `history::a_boolean_referencing_a_removed_tool_reports_a_history_blocker` | assertion `left == right` failed  |
| `history::a_join_before_any_body_makes_and_names_the_first_body` | assertion `left == right` failed: 2 of 2 features rebuilt; unverified: verification turned off  |
| `history::a_join_that_merges_no_body_targets_its_output_body` | assertion `left == right` failed: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board… |
| `history::an_unused_joint_origin_does_not_stop_later_body_history` | assertion `left == right` failed  |
| `history::as_built_joints_between_features_do_not_stop_history` | assertion `left == right` failed  |
| `history::body_patterns_use_names_assigned_by_earlier_features` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::extrude_output_consumed_by_a_later_join_keeps_its_history_binding_and_replays` | assertion `left == right` failed  |
| `history::later_body_mirrors_require_boolean_tools_to_be_retained` | assertion failed: history_line(&report).contains("earlier feature has not named")  |
| `history::parts_inside_an_assembly_keep_their_own_body_and_face_colours` | assertion `left == right` failed  |
| `history::patterns_refuse_unnamed_bodies_and_excessive_rectangular_products` | assertion failed: history_line(&report).contains("body without an earlier mapped name")  |
| `history::stored_geometry_without_bodies_is_refused_specifically` | assertion failed: history_line(&report).contains("it holds no bodies")  |
| `history::through_all_cuts_accept_unique_generated_result_bodies` | assertion failed: history_line(&report).contains("through-all cut has no earlier named body")  |

### Operation operands, history classification, and reporting

| Test | Original failure |
| --- | --- |
| `history::a_design_cadmpeg_decodes_no_feature_of_is_a_stop_not_a_design_without_history` | called `Result::unwrap()` on an `Err` value: "not of the form codec:name at line 1 column 408"  |
| `history::a_design_extent_the_design_leaves_unstated_is_refused_not_guessed` | 2 of 2 features rebuilt; unverified: verification turned off  |
| `history::a_face_end_does_not_silently_reverse_the_extrude` | assertion failed: history_line(&report).contains("not along the selected extrude side")  |
| `history::a_host_evaluator_proves_a_blend_and_verifies_the_fixture` | assertion `left == right` failed  |
| `history::a_mirror_of_a_draft_is_refused_by_name` | assertion failed: document["features"].as_array().unwrap().iter().any(\|f\| f["type"] == "draft")  |
| `history::a_native_feature_named_as_built_still_stops_history` | assertion `left == right` failed  |
| `history::a_plain_drilled_to_face_hole_keeps_its_shoulder_depth` | history stopped at feature "Hole": its face is not proven to exist before the hole (3 of 4 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off  |
| `history::a_revolve_about_a_line_of_its_sketch_keeps_that_line` | assertion `left == right` failed  |
| `history::a_sketch_and_extrude_history_is_written` | assertion `left == right` failed  |
| `history::a_symmetric_through_all_extent_is_mapped` | assertion `left == right` failed  |
| `history::a_two_sided_extrude_can_end_at_a_face_along_the_positive_normal` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::blends_select_symmetric_edges_by_their_own_input_geometry` | assertion `left == right` failed  |
| `history::bounded_conics_and_weighted_beziers_preserve_their_shape` | called `Result::unwrap()` on an `Err` value: "unknown field `axis_angle`, expected one of `vertex`, `axis`, `focal`, `range` at line 1 column 2619"  |
| `history::bounded_entry_recess_points_follow_the_existing_version_gate` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `history::boxes_along_the_model_axes_become_solidcraft_boxes` | assertion `left == right` failed  |
| `history::cc0_freecad_mirror_and_full_turn_match_recipe_volumes` | S13c.FCStd:  |
| `history::cc0_freecad_subshape_binder_keeps_the_earlier_pad` | assertion `left == right` failed  |
| `history::coils_become_solidcraft_coils` | assertion `left == right` failed  |
| `history::coils_solidcraft_cannot_build_flatten_the_history` | assertion `left == right` failed  |
| `history::composite_mirrors_chain_multiple_reflections_and_circular_copies` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::composite_mirrors_multiply_the_previous_instance_set_in_order` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::conical_helical_sweeps_name_the_missing_solidcraft_option` | assertion failed: history_line(&report).contains("no radial growth or cone angle")  |
| `history::countersink_to_face_with_a_drill_point_keeps_later_history` | history stopped at feature "Hole": its face is not proven to exist before the hole (3 of 5 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off  |
| `history::drafted_same_side_spans_keep_their_refusal_on_052` | assertion failed: history_line(&report).contains("draft on a symmetric or two-sided extrude")  |
| `history::equal_weight_rational_splines_are_polynomial_control_splines` | assertion `left == right` failed: [Loss { severity: Info, subject: "step/design.parametric-records-omitted", code: Some("step/design.parametric-records-omitted"), detail: "9 parametric/design record(s) were not represent… |
| `history::freecad_f13a_keeps_its_helix_and_replays_at_the_recipe_volume` | called `Result::unwrap()` on an `Err` value: Checks { message: "cadmpeg's model of it fails its checks (1 errors): evaluation evaluates the tool body of fcstd:design:feature#AdditiveHelix, whose operation in the evaluati… |
| `history::full_turn_endpoints_keep_only_distinct_instances` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::inventor_native_record_classes_explain_the_stop_without_guessing_sheet_metal` | called `Result::unwrap()` on an `Err` value: "unknown variant `sketch_profiles`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principa… |
| `history::later_patterns_can_select_a_whole_composite_mirror_result` | assertion failed: history_line(&report).starts_with("4 of 4 features rebuilt")  |
| `history::multi_side_tapers_require_052_and_preserve_travel` | assertion `left == right` failed  |
| `history::nonuniform_spline_projected_copies_keep_every_control_point` | [Loss { severity: Info, subject: "step/design.parametric-records-omitted", code: Some("step/design.parametric-records-omitted"), detail: "6 parametric/design record(s) were not represented in STEP: scope=1, container=1, … |
| `history::one_sided_extrude_draft_keeps_its_sign_in_both_directions` | assertion `left == right` failed  |
| `history::partial_circular_patterns_include_both_ends` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::partial_helices_keep_the_target_in_parts_and_assemblies` | assertion failed: report.outcome().unwrap().features.iter().any(\|f\|  |
| `history::partial_history_is_not_required_to_keep_sketches_without_timeline_rows` | assertion `left == right` failed  |
| `history::parts_keep_their_histories_inside_an_assembly` | assertion `left == right` failed  |
| `history::placed_cylinders_and_cones_become_solidcraft_primitives` | assertion `left == right` failed  |
| `history::plane_ended_extrudes_follow_a_placed_sketch_normal` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::plane_ended_extrudes_keep_start_offsets_and_two_sided_travel` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::projection_leaves_a_document_with_model_history_alone` | assertion failed: report.losses().is_empty()  |
| `history::regular_explicit_pattern_locations_map_to_spacing_and_span` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::revolve_axis_sources_use_the_resolved_line_placement` | called `Result::unwrap()` on an `Err` value: "axis: resolved: direction must have unit length at line 1 column 1051"  |
| `history::revolve_construction_options_map_or_name_the_face_maker` | 2 of 2 features rebuilt; unverified: verification turned off  |
| `history::sheet_extrudes_write_surface_features_only_for_new_targets` | assertion failed: document["features"].as_array().unwrap().iter().any(\|f\|  |
| `history::solid_edge_protrusions_and_cutouts_keep_through_all_extents` | 0.52.0: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_… |
| `history::spheres_and_tori_become_solidcraft_primitives` | assertion `left == right` failed  |
| `history::split_face_history_refuses_old_targets_and_missing_input_geometry` |   |
| `history::split_non_blind_extrudes_keep_one_source_outcome_and_each_draft` | assertion `left != right` failed  |
| `history::split_pieces_that_cannot_be_told_apart_are_not_selected_later` | assertion `left == right` failed  |
| `history::stored_geometry_alone_becomes_an_import_without_lost_history` | assertion `left == right` failed  |
| `history::stored_geometry_keeps_the_features_after_it` | assertion `left == right` failed  |
| `history::surface_revolves_short_of_a_full_turn_map` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::transition_geometry_absent_still_blocks_an_unmappable_cut` | assertion `left == right` failed  |
| `history::transition_geometry_changed_still_blocks_an_unmappable_cut` | assertion `left == right` failed  |
| `history::transition_geometry_unchanged_leaves_out_an_unmappable_cut_and_continues` | assertion `left == right` failed  |
| `history::two_linear_stages_become_a_rectangular_pattern` | assertion failed: history_line(&report).starts_with("3 of 3 features rebuilt")  |
| `history::unsupported_end_combinations_keep_specific_refusals` | assertion failed: history_line(&report).contains("draft on a symmetric or two-sided extrude")  |
| `history::used_datum_helpers_keep_the_resolved_dependent_sketch_and_replay` | assertion failed: report.losses().iter().any(\|loss\|  |

### Sketch constraints and parameter bindings

| Test | Original failure |
| --- | --- |
| `history::a_design_of_parameters_alone_is_written_with_its_parameters` | assertion `left == right` failed  |
| `history::a_loose_corner_is_held_so_a_parameter_edit_moves_only_what_it_drives` | assertion `left == right` failed: []  |
| `history::a_partial_revolve_angle_follows_the_parameter_that_sets_it` | 90 deg  |
| `history::a_sketch_on_the_end_of_a_feature_moves_with_the_dimensions_that_place_it` | assertion `left == right` failed: {"id":3,"name":"Pocket sketch","plane":{"plane":{"origin":[0.0,0.0,10.0],"x_dir":[-1.0,0.0,0.0],"y_dir":[0.0,-1.0,0.0]},"type":"custom"},"sketch":{"constraints":[],"curves":[{"c":1,"cons… |
| `history::additional_sketch_relations_keep_their_intent_and_cube_volume` | index out of bounds: the len is 0 but the index is 0  |
| `history::an_inventor_part_keeps_its_parameter_expressions` | d1: 25mm  |
| `history::an_inventor_parts_hole_center_alignments_are_carried` | circle "c1" has no dimension on its center  |
| `history::cc0_spreadsheet_formulas_keep_their_decoded_parameter_dependencies` | assertion failed: params.iter().any(\|p\|  |
| `history::fixed_curves_hold_the_radius_and_ellipse_radius_dimensions_use_the_minor_radius` | assertion `left == right` failed  |
| `history::nonuniform_spline_constraints_follow_chain_endpoints_and_fixed_pieces` | [Loss { severity: Info, subject: "step/design.parametric-records-omitted", code: Some("step/design.parametric-records-omitted"), detail: "6 parametric/design record(s) were not represented in STEP: scope=1, container=1, … |
| `history::static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations` | assertion failed: constraints.iter().any(\|c\| c["type"] == "pattern_radius")  |

### Selected profiles and geometric proof

| Test | Original failure |
| --- | --- |
| `history::a_hole_to_an_earlier_cap_keeps_a_point_on_that_face` | history stopped at feature "Hole": its face is not proven to exist before the hole (3 of 4 features rebuilt); the rest is the imported final shape; prefix unverified: verification turned off  |
| `history::a_list_of_profile_loops_leaves_unused_curves_construction` | assertion `left == right` failed: [("l1", false), ("c1", false), ("c2", false), ("l2", false), ("l3", false), ("l4", false), ("l5", false)]  |
| `history::a_loop_no_feature_takes_is_written_as_construction` | true  |
| `history::a_region_whose_holes_cross_is_named_by_a_point` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::a_selected_crossed_loop_maps_to_its_atomic_regions` | assertion `left == right` failed  |
| `history::a_self_intersection_between_endpoints_splits_the_profile` | called `Result::unwrap()` on an `Err` value: Error("invalid type: null, expected a sequence", line: 0, column: 0)  |
| `history::an_extrude_whose_region_matches_the_source_end_cap_is_kept_and_proven` | assertion failed: !extrude.profile_unverified  |
| `history::an_inferred_native_profile_is_kept_only_when_the_body_check_confirms_it` | assertion `left == right` failed  |
| `history::an_inferred_native_profile_is_refused_without_a_matching_body_check` | assertion failed: report.outcome().unwrap().features[1].reason.as_deref().unwrap().contains("could not be confirmed")  |
| `history::an_inventor_shaped_extrude_needs_confirmation_for_several_profiles` | assertion `left == right` failed  |
| `history::an_open_selected_curve_candidate_can_fall_back_to_a_confirmed_carrier` | assertion `left == right` failed  |
| `history::curves_bounding_no_profile_a_feature_uses_are_written_as_construction` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::listed_concentric_profiles_with_a_thin_gap_are_one_annulus` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::loops_that_share_part_of_an_edge_are_named_by_points` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::native_selections_resolve_one_even_odd_region` | assertion failed: history_line(&report).starts_with("2 of 2 features rebuilt")  |
| `history::nonuniform_spline_profiles_keep_one_closed_loop_and_extrude` | [Loss { severity: Info, subject: "step/design.parametric-records-omitted", code: Some("step/design.parametric-records-omitted"), detail: "9 parametric/design record(s) were not represented in STEP: scope=1, container=1, … |
| `history::revolve_axis_requires_source_resolution_even_with_a_straight_profile_edge` | assertion failed: history_line(&report).contains("revolve axis is not resolved")  |
| `history::selecting_nested_loops_leaves_the_inner_one_a_hole` | assertion `left == right` failed  |
| `history::solid_edge_design_profiles_without_a_plane_are_not_invented` | assertion failed: !document["features"].as_array().unwrap().iter().any(\|feature\|  |
| `history::solidcraft_region_centroids_are_refused_without_proven_interior_selections` | assertion failed: extrude.reason.as_deref().unwrap().contains("without proven interior selections")  |
| `history::split_object_and_through_all_keep_their_ends_and_refuse_intersection` | assertion `left == right` failed  |

### Primitive/sweep fixture conversion and topology provenance

| Test | Original failure |
| --- | --- |
| `topological_edges::topological_body_arcs_use_the_shared_exact_circle_measurements` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::topological_closed_chains_refuse_unproven_traversal_with_twist_and_scale` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::topological_closed_sweep_paths_keep_the_traversal_refusal` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::topological_histories_keep_the_original_position_when_the_source_cannot_be_compared` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::topological_paths_keep_a_named_refusal_for_older_targets_and_missing_replays` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::topological_paths_prove_every_edge_and_refuse_ambiguous_or_split_bodies` | called `Option::unwrap()` on a `None` value  |
| `topological_edges::topological_paths_refuse_disconnected_input_geometry_before_replay` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::topological_sketch_wires_resolve_only_to_their_own_exact_curves` | Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], board_source_i… |
| `topological_edges::unchecked_topological_histories_keep_the_original_visible` | assertion `left == right` failed  |
