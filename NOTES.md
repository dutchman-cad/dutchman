# Non-native assertion failures after the cadmpeg switch

Inventory: all 98 rows of switch-asserts-other.tsv, grouped by panic site and
message shape with `.lane/group.py`: **54 groups** (40 JSON-null failures,
6 empty-array failures, and 52 singleton groups). The seven array-index failures
include one additional singleton indexing element 1 of an array of length 1.
The script extracts each named panic from the supplied nextest log, including
left/right assertion values, without printing the full log.

## Changes and limits

- One timeline fixture now reorders the actual design container members instead
  of appending obsolete model assembly_joint features. It reads the edited typed
  design directly, avoiding test_products::read, which would recreate the joints
  in their previous order from the projected assembly_joints view. Non-joint
  members retain their slots. The expected reverse joint order is unchanged.
- Two topological fixtures now supply fully qualified edge identities. Previously
  the adapter qualified every matching string, including the CADIR enum tags
  `ring` and `second`. These fixture-only identity changes preserve all samples,
  controls, selections and assertions. They remove the reported deserialization
  blockers; they do not establish that downstream sweep mapping passes.
- The Alibre test is already repaired in the starting head; no duplicate edit.
- The other **94 tests remain unresolved**. This is not a passing-test claim.
  No golden, refusal text, report expectation, placement, or feature-kind encoding
  was changed. All runtime verification must run in CI, as requested.

## Adapter requests and unresolved behavior

The largest group is a fixture round-trip gap, not permission to insert empty
arrays. `ir_wire::to_value` overlays Rows::finish, which emits features, sketches,
entities and constraints, but neither history_bodies nor feature_input_topologies.
The legacy adapter drops history_bodies entirely and translates sampled input
states one way. A fixture that constructs a Model and serializes it again loses
these editable arenas. Preserve stored evaluations, producer/consumer relationships,
state_of, and complete topology in a test view before migrating these edits.
Reconstructing history from final geometry would change the tests' meaning.

The six empty-array panics include four closed-spline profile tests and two
parameter/constraint tests. They require lossless sketch profiles and parameter
bindings in the fixture adapter. The length-one panic is the captured-base body
move fixture. Keep every expected feature and geometry until that translation
is restored.

Additional adapter requests (legacy*.rs deliberately untouched):

- Qualify only identity/reference fields, never enum tags. The two local fixture
  fixes avoid collisions here but do not repair the adapter generally.
- Preserve owning component, selected sketch regions, native selections and face
  metadata. Several assembly tests cannot even find their projected extrude rows;
  the missing feature is not evidence to weaken ownership assertions.
- Preserve joint connector occurrence paths and subelements. The shared joint
  recipe currently drops nested subelements, and represents external operands as
  a native `external` occurrence. This explains wrong endpoint paths and the
  inserted-design refusal. Grounded nested endpoints also lose their path.
- Preserve unsupported joint family names through a typed native representation:
  rack_pinion is not a typed Motion variant. Preserve independent bounds and
  fixed-limit refusals rather than stripping them to deserialize.
- Revisit the FreeCAD macro/report and CLI narrow failures after restoring feature
  kinds: the extracted topological report failures also contain `native is not
  mapped yet` further down their reports, despite their first panic not naming it.

Independent production questions remain: stored-body names (Block versus Stored
solid), source-world-pose preservation (x=200 emitted versus x=100 source), and
structured historical face identity. In body::named, deserializing the typed
OrderedSelection rejects the old direct face target before its later legacy
face/body matching. Supporting Entity(TopoName) must prove the historical identity,
not guess a final face. No production behavior was changed without that proof.

## Validation

- `cargo fmt --all --check`: passed after both fixture edits.
- `git diff --check`: passed.
- No build, Rust tests, generators, buildq job, or GitHub polling was run.
- CI still needs the core timeline regression and both topological regressions,
  followed by all 98 inventory tests after the adapter repairs.

## Complete grouped inventory

Each group below retains its original test names and panic signature. Counts sum
to 98. “Unresolved” means no passing result or expectation change is claimed.

### index.rs:78 — 40 test(s)

Panic: access index N of JSON null.

Unresolved; retain the assertions.

- `tests::joint_attachment_offsets_grounding_and_operand_refusals_are_explicit`
- `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane`
- `a_consumed_body_without_a_producer_reuses_the_body_it_is_a_state_of`
- `a_fillet_of_tangency_weight_one_maps_as_a_circular_fillet`
- `a_historical_face_without_edge_geometry_is_refused_for_that_reason`
- `a_hole_on_a_historical_plane_the_cube_never_had_is_refused`
- `a_measured_difference_keeps_the_source_base_before_the_failed_edit`
- `a_missing_recipe_imports_its_stored_result_and_a_later_fillet_maps`
- `a_new_body_extrude_to_a_historical_curved_face_imports_its_result_and_later_features_continue`
- `a_refused_curved_end_imports_its_stored_new_body_and_later_features_continue`
- `a_split_of_a_base_features_body_does_not_import_it_twice`
- `a_split_reuses_a_base_import_selected_by_the_final_body_identity`
- `a_split_with_a_native_target_splits_the_body_it_consumed`
- `a_stepped_shape_target_keeps_a_named_stop`
- `a_stored_result_reports_an_external_profile_only_for_the_affected_feature`
- `blends_keep_multiple_picks_and_groups_and_refuse_repeated_geometry_and_weights`
- `closed_blends_distinguish_missing_historical_carriers_from_non_circular_curves`
- `closed_circle_blends_refuse_ellipses_whose_samples_alias_a_circle`
- `curved_hole_entries_keep_older_targets_open_with_a_named_blocker`
- `curved_hole_entries_require_replay_even_when_the_plane_is_known`
- `curved_end_joins_unrelated_refusals_and_missing_results_still_stop`
- `cylindrical_drafts_select_the_wall_and_write_both_taper_directions`
- `drafts_require_selected_faces_on_the_target_body`
- `historical_curved_end_requires_bounded_states_and_unique_face_membership`
- `measured_inference_precedes_an_eligible_stored_result`
- `multibody_blends_keep_unsupported_dimensions_refused`
- `missing_recipes_without_a_stored_result_and_cuts_still_stop`
- `offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input`
- `offset_faces_refuse_faces_of_several_bodies_or_without_an_owner`
- `offset_faces_refuse_input_topology_without_unique_body_ownership`
- `offset_faces_count_live_bodies_instead_of_source_aliases`
- `opaque_generated_edge_identities_are_supported_cadir_but_need_source_geometry`
- `shells_require_their_own_historical_input_faces`
- `split_face_history_maps_flat_tool_faces_to_their_plane`
- `split_face_history_refuses_tool_faces_it_cannot_extend_to_one_plane`
- `split_face_history_refuses_unresolved_tool_faces_and_unextended_tools`
- `through_next_extrudes_require_input_geometry_and_result_replay`
- `through_next_extrudes_keep_fixture_geometry_without_input_faces`
- `variable_fillet_generated_edge_without_radius_origin_keeps_source_geometry`
- `variable_fillet_without_radius_origin_keeps_source_geometry`

### index.rs:72 — 6 test(s)

Panic: access index N of JSON array of length 0.

Unresolved; retain the assertions.

- `a_circle_keeps_its_closed_periodic_spline_hole`
- `a_clamped_nonperiodic_closed_spline_also_bounds_a_hole`
- `opening_the_spline_does_not_infer_a_hole`
- `weighted_periodic_splines_name_solidcrafts_missing_weights`
- `signed_axis_dimensions_keep_their_expression_and_drive_positive_magnitudes`
- `sketch_entity_distances_keep_expressions_driving_geometry`

### assembly.rs:8648 — 1 test(s)

Panic: 0.0, 0.0, 30.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]].

Unresolved; retain the assertions.

- `assembly::tests::a_frame_named_through_its_container_is_moved_into_the_part_it_is_on`

### assembly.rs:8898 — 1 test(s)

Panic: 1: it joins a component of another design"].

Unresolved; retain the assertions.

- `assembly::tests::a_design_inserted_into_this_one_is_placed_and_joined_as_a_whole`

### assembly.rs:7155 — 1 test(s)

Panic: [[1.0, 0.0, 0.0, 200.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] != [[1.0, 0.0, 0.0, 100.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]].

Unresolved; retain the assertions.

- `assembly::tests::a_joint_picking_an_inserted_containers_child_keeps_its_source_world_pose`

### assembly.rs:6096 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `assembly::tests::a_folded_fusion_root_keeps_the_history_no_component_owns`

### assembly.rs:6306 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `assembly::tests::a_native_selection_of_the_same_sketch_does_not_stop_the_instance_check`

### assembly.rs:6288 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `assembly::tests::a_repeated_component_checks_every_curve_for_a_whole_sketch_selection`

### assembly.rs:6166 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `assembly::tests::historical_face_metadata_carries_the_sketch_and_preserves_the_face_fallback`

### assembly.rs:8992 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `assembly::tests::a_grounded_nested_occurrence_keeps_its_world_placement`

CI comparison: left: [0]; right: [0, 1]

### assembly.rs:9155 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `assembly::tests::a_nested_occurrence_named_by_its_key_alone_is_found_inside_its_container`

CI comparison: left: [([0], [0, 1])]; right: [([0, 0], [0, 1])]

### assembly.rs:7756 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `assembly::tests::an_outer_joint_places_an_unposed_holder_with_its_internal_joint`

CI comparison: left: false; right: true

### assembly.rs:6358 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `assembly::tests::each_components_own_history_comes_with_the_component`

CI comparison: left: 0; right: 4

### assembly.rs:8964 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `assembly::tests::fixed_joints_join_the_placements_they_name`

CI comparison: left: [([0, 0], [0, 1]), ([], [0]), ([0, 0], [0])]; right: [([0, 0], [0, 1]), ([], [0]), ([0, 0], [0, 1])]

### assembly.rs:6751 — 1 test(s)

Panic: `left == right` failed.

Typed timeline fixture repair in assembly.rs; pending CI.

- `assembly::tests::joints_solve_in_timeline_order_not_id_order`

CI comparison: left: [[0, 0], [0, 1], [1]]; right: [[1], [0, 1], [0, 0]]

### assembly.rs:3269 — 1 test(s)

Panic: failed: doc["appearances"]["bodies"].get(expected).is_some().

Unresolved; retain the assertions.

- `saved_wire_edges_keep_the_solid_bodys_original_name`

### assembly.rs:6233 — 1 test(s)

Panic: failed: feature_ids(&part).contains(&"synthetic:model:feature#sketch".to_owned()).

Unresolved; retain the assertions.

- `assembly::tests::a_repeated_component_carries_a_sketch_at_the_only_fitting_instance`

### assembly.rs:6275 — 1 test(s)

Panic: failed: feature_ids(&part).contains(&"synthetic:model:feature#sketch".to_owned()).

Unresolved; retain the assertions.

- `assembly::tests::a_repeated_component_uses_region_boundaries_to_place_a_sketch`

### assembly.rs:3368 — 1 test(s)

Panic: failed: looks.contains_key(if stored { "Stored solid" } else { "Block" }).

Unresolved; retain the assertions.

- `an_unwritable_sibling_keeps_the_written_bodys_appearance`

### assembly.rs:6850 — 1 test(s)

Panic: out of bounds: the len is 0 but the index is 0.

Unresolved; retain the assertions.

- `assembly::tests::revolute_limits_are_kept_and_a_one_sided_one_is_left_out`

### cli.rs:3516 — 1 test(s)

Panic: .FCStd: reads geometry.

Unresolved; retain the assertions.

- `an_unchecked_partial_history_names_no_verify_only_when_it_was_passed`

### cli.rs:3331 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `narrow_finds_the_first_failing_feature_and_says_each_step`

### cli.rs:3998 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `low_memory_keeps_editable_history_unverified_and_the_original_shape_visible`

CI comparison: left: String("flattened"); right: "unverified"

### cli.rs:3443 — 1 test(s)

Panic: `left == right` failed: {"bracket":null,"failing_parts":0,"features":null,"first_failing_feature":null,"known_failure":null,"part":null,"parts":1,"recipe":null,"schema":"dutchman.narrow/1","scope":nul.

Unresolved; retain the assertions.

- `narrow_survives_a_feature_that_crashes_or_hangs_the_converter`

CI comparison: left: Null; right: 2

### cli.rs:3386 — 1 test(s)

Panic: failed: !stopped.status.success().

Unresolved; retain the assertions.

- `narrow_resumes_after_it_is_killed_without_repeating_finished_trials`

### decode.rs:1972 — 1 test(s)

Panic: `Result::unwrap()` on an `Err` value: Error("unknown field `kind`, expected one of `operation`, `assembly`, `refine`, `fuzzy_tolerance`", line: 0, column: 0).

Already repaired at this worktree head: typed definition.operation and literal suppression; pending CI.

- `decode::tests::alibre_history_rows_drop_the_history_note`

### helpers.rs:38 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `unused_coordinate_system_does_not_flatten_a_pad`

### helpers.rs:85 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `used_subshape_binder_reports_missing_source_geometry`

### helpers.rs:64 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `used_point_reports_the_missing_dependent_placement`

CI comparison: left: NotNeeded; right: Blocked

### helpers.rs:204 — 1 test(s)

Panic: failed: !matches!(outcome.check, Check::Flattened(_)).

Unresolved; retain the assertions.

- `a_point_used_by_a_resolved_coordinate_system_keeps_history`

### helpers.rs:127 — 1 test(s)

Panic: failed: mapping.features.is_ok().

Unresolved; retain the assertions.

- `shape_binder_source_plane_is_carried_in_the_attached_sketch`

### index.rs:72 — 1 test(s)

Panic: access index N of JSON array of length 1.

Unresolved; retain the assertions.

- `body_moves_rebuild_from_a_captured_base_with_two_identity_aliases`

### mcp.rs:299 — 1 test(s)

Panic: failed: report["features"]["verdicts"][verdict].as_u64().unwrap() > 0.

Unresolved; retain the assertions.

- `freecad_contents_matches_the_cli_report_without_writing_a_design`

### ops.rs:833 — 1 test(s)

Panic: `Result::unwrap()` on an `Err` value: "its body selection is not completely readable: unknown variant `face`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `s.

Unresolved; retain the assertions.

- `design_history::ops::face_extent_tests::face_origins_and_limits_preserve_historical_operands`

### preflight.rs:296 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `freecad_planning_matches_the_build_feature`

CI comparison: left: SolidOnly; right: FullHistory

### sketch.rs:2587 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `history::sketch::tests::a_decoded_fusion_sketch_matches_its_golden_copy`

### tests.rs:636 — 1 test(s)

Panic: `Result::unwrap()` on an `Err` value: "unknown variant `rack_pinion`, expected one of `rigid`, `revolute`, `slider`, `cylindrical`, `planar`, `ball`, `pin_slot`, `native` at line 1 column 1638".

Unresolved; retain the assertions.

- `tests::unsupported_joint_families_and_fixed_limits_have_specific_notes`

### tests.rs:769 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `tests::cadir_joint_families_and_independent_bounds_are_mapped`

CI comparison: left: Null; right: "Cylindrical"

### tests.rs:226 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `tests::freecad_refusals_stop_the_prefix_and_keep_later_sketches`

CI comparison: left: Blocked; right: Mapped

### tests.rs:801 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `tests::joints_core_left_out_are_reported_only_when_the_macro_cannot_build_them`

CI comparison: left: Null; right: "Cylindrical"

### tests.rs:162 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `tests::partial_history_keeps_pad_and_sketch_beside_the_final_step`

CI comparison: left: Import; right: PartialHistory

### tests.rs:271 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `tests::shared_mapping_failure_keeps_later_sketches_but_no_later_solids`

CI comparison: left: Blocked; right: Mapped

### tests.rs:123 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `tests::synthetic_histories_match_macro_goldens`

CI comparison: left: Import; right: PartialHistory

### tests.rs:299 — 1 test(s)

Panic: failed: report.losses().iter().any(|loss|.

Unresolved; retain the assertions.

- `tests::partial_prefix_uses_timeline_order_and_excludes_suppressed_features`

### tests.rs:444 — 1 test(s)

Panic: failed: script.contains("parameter_table(json.loads(").

Unresolved; retain the assertions.

- `tests::sketch_constraints_keep_their_evaluated_dimensions`

### topological_edges.rs:452 — 1 test(s)

Panic: `Option::unwrap()` on a `None` value.

Unresolved; retain the assertions.

- `topological_paths_prove_every_edge_and_refuse_ambiguous_or_split_bodies`

### topological_edges.rs:28 — 1 test(s)

Panic: `Result::unwrap()` on an `Err` value: "content: unknown variant `test:historical:edge#ring`, expected `vertex` or `ring` at line 1 column 10815".

Qualified ring edge identity in topological_edges.rs; construction panic repaired, downstream mapping pending CI.

- `topological_closed_sweep_paths_keep_the_traversal_refusal`

### topological_edges.rs:28 — 1 test(s)

Panic: `Result::unwrap()` on an `Err` value: "unknown variant `test:historical:edge#second`, expected `second` at line 1 column 34201".

Qualified second edge identity in topological_edges.rs; construction panic repaired, downstream mapping pending CI.

- `topological_closed_chains_refuse_unproven_traversal_with_twist_and_scale`

### topological_edges.rs:799 — 1 test(s)

Panic: `left == right` failed.

Unresolved; retain the assertions.

- `unchecked_topological_histories_keep_the_original_visible`

CI comparison: left: Import; right: PartialHistory

### topological_edges.rs:397 — 1 test(s)

Panic: { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], b.

Unresolved; retain the assertions.

- `topological_body_arcs_use_the_shared_exact_circle_measurements`

### topological_edges.rs:732 — 1 test(s)

Panic: { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], b.

Unresolved; retain the assertions.

- `topological_histories_keep_the_original_position_when_the_source_cannot_be_compared`

### topological_edges.rs:210 — 1 test(s)

Panic: { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], b.

Unresolved; retain the assertions.

- `topological_paths_keep_a_named_refusal_for_older_targets_and_missing_replays`

### topological_edges.rs:233 — 1 test(s)

Panic: { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], b.

Unresolved; retain the assertions.

- `topological_paths_refuse_disconnected_input_geometry_before_replay`

### topological_edges.rs:547 — 1 test(s)

Panic: { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: None, board_variants: [], board_source_inputs: [], b.

Unresolved; retain the assertions.

- `topological_sketch_wires_resolve_only_to_their_own_exact_curves`

