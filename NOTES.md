# Dress-up and repetition fixture translation

Partial repair; no claim that the history failures pass. No Cargo commands were run, per the job instruction.

Implemented a separate legacy_dress_up.rs module with an additive hook in legacy.rs. It emits pinned cadmpeg 2030033 typed fillet/chamfer sets, shell thickness, offsets, fixed-plane draft constructions, feature-seed linear/circular/path/mirror/composite layouts. The blend projection now reads typed sets and retains its existing checks. Variable stations are typed but projection still refuses them for lack of proven chain direction. Added schema-deserialization and typed blend projection regression tests.

Checks: direct rustfmt formatting/check passed for changed implementation files; git diff --check passed. Cargo build, schema tests, history tests, clippy, and CI remain unrun.

## Remaining work and blockers

- Historical fixture input topology is removed by ir_wire; projections read stored design evaluations instead. Translating selections alone does not recreate those evaluations or their geometry. Historical blend, shell, offset, and draft fixtures therefore still need a synthetic evaluation/topology bridge.
- Variable and closed-circle blends still need chain-origin and reference-side projection support. The current projection deliberately retains named refusals rather than guessing.
- Body/mixed/unresolved pattern seeds, explicit offsets/angles, omissions, and unsupported layout options still need lossless translations. The module currently handles whole-feature seeds and regular layouts.
- Thin feature fixture translation has not been implemented. Existing typed thin design records remain on their existing projection path.

## CI failure inventory

These are related failing tests from failures.tsv; changes address operand shape only, and the remaining limitations above apply.

- `a_chord_length_fillet_maps_to_solidcraft_s_chord_style`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_distance_angle_chamfer_requires_perpendicular_input_faces`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_feature_pattern_names_its_seed`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `a_fillet_of_tangency_weight_one_maps_as_a_circular_fillet`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_fillet_remains_mapped_when_standing_up`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_fixed_plane_draft_pulls_along_its_neutral_faces_outward_normal`: typed draft construction and implicit pull projection; input-state bridge still required.
- `a_flipped_draft_pulls_against_its_neutral_face_and_writes_the_angles_size`: typed draft construction and implicit pull projection; input-state bridge still required.
- `a_host_evaluator_proves_a_blend_and_verifies_the_fixture`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_mirror_of_a_draft_is_refused_by_name`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `a_mirror_of_features_becomes_a_solidcraft_mirror`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `a_missing_recipe_imports_its_stored_result_and_a_later_fillet_maps`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_prefix_inside_the_source_shape_is_not_kept_when_only_a_blend_follows`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_replay_that_runs_out_of_time_refuses_the_blend`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `a_sketchless_extrude_whose_body_a_later_fillet_changes_says_why_it_stops`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `arc_angle_chamfers_keep_older_targets`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_keep_multiple_picks_and_groups_and_refuse_repeated_geometry_and_weights`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_on_a_full_circle_need_the_circle_its_faces_and_the_source_cut`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_refuse_missing_foreign_or_ambiguous_input_geometry`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_refuse_unsupported_dimensions`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_refuse_unsupported_dimensions_and_unordered_reference_faces`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_select_symmetric_edges_by_their_own_input_geometry`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `blends_without_a_solidcraft_to_replay_the_history_are_refused`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `body_mirrors_select_named_bodies_and_keep_the_plane`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `body_patterns_resolve_generated_and_input_state_seeds`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `body_patterns_use_names_assigned_by_earlier_features`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `cc0_freecad_mirror_and_full_turn_match_recipe_volumes`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `closed_blends_distinguish_missing_historical_carriers_from_non_circular_curves`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `closed_circle_blends_keep_older_targets_and_non_circular_curves_refused`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `closed_circle_blends_refuse_ellipses_whose_samples_alias_a_circle`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `composite_mirrors_chain_multiple_reflections_and_circular_copies`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `composite_mirrors_multiply_the_previous_instance_set_in_order`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `cylindrical_drafts_select_the_wall_and_write_both_taper_directions`: typed draft construction and implicit pull projection; input-state bridge still required.
- `drafted_same_side_spans_keep_their_refusal_on_052`: typed draft construction and implicit pull projection; input-state bridge still required.
- `drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason`: typed draft construction and implicit pull projection; input-state bridge still required.
- `drafts_require_selected_faces_on_the_target_body`: typed draft construction and implicit pull projection; input-state bridge still required.
- `drafts_that_are_not_mapped_yet_are_refused_by_name`: typed draft construction and implicit pull projection; input-state bridge still required.
- `later_body_mirrors_require_boolean_tools_to_be_retained`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `later_patterns_can_select_a_whole_composite_mirror_result`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `multibody_blends_keep_unsupported_dimensions_refused`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `offset_faces_count_live_bodies_instead_of_source_aliases`: typed shell/offset operands; input-state bridge still required.
- `offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input`: typed shell/offset operands; input-state bridge still required.
- `offset_faces_refuse_faces_of_several_bodies_or_without_an_owner`: typed shell/offset operands; input-state bridge still required.
- `offset_faces_refuse_input_topology_without_unique_body_ownership`: typed shell/offset operands; input-state bridge still required.
- `one_sided_extrude_draft_keeps_its_sign_in_both_directions`: typed draft construction and implicit pull projection; input-state bridge still required.
- `partial_circular_patterns_include_both_ends`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `path_patterns_use_mapped_sketch_curves_and_arc_length_spacing`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `pattern_refusals_identify_the_unrepresentable_option`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `patterns_refuse_unnamed_bodies_and_excessive_rectangular_products`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `regular_explicit_pattern_locations_map_to_spacing_and_span`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `shells_map_historical_input_faces_and_signed_direction`: typed shell/offset operands; input-state bridge still required.
- `shells_require_their_own_historical_input_faces`: typed shell/offset operands; input-state bridge still required.
- `split_non_blind_extrudes_keep_one_source_outcome_and_each_draft`: typed draft construction and implicit pull projection; input-state bridge still required.
- `static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `two_linear_stages_become_a_rectangular_pattern`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `unequal_chamfers_need_their_face_on_the_source_body_and_in_solidcraft`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals`: typed repetition layout and feature-seed translation; remaining pattern limits apply.
- `variable_fillet_generated_edge_without_radius_origin_keeps_source_geometry`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
- `variable_fillet_without_radius_origin_keeps_source_geometry`: typed blend sets and size projection; input-state/chain/reference-side limits still apply.
