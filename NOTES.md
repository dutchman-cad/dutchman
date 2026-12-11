# Spline relations and repeated selections

Source audit against bb2bc02a and cadmpeg 5f5928f334. No tests were run: this lane explicitly prohibits them. “Fixed” below identifies the reported failure addressed in source, not a passing test result. No expectations or refusal assertions were changed.

## Changes

- `legacy_body::pick` and `legacy_dress_up::picks` give each synthetic topology member a generated name with an explicit discriminator. Previously all picks had the same feature-result target; resolved geometry is excluded from cadmpeg member identity, so distinct faces were rejected as duplicate members. Resolved identities and order remain unchanged.
- Generated body seeds likewise distinguish members while retaining their producer and pinned state. Dress-up selections now accept resolved-set operands through the existing body adapter.
- The planar constraint adapter and projector retain neutral curvature relations instead of falling back to native relations. This addresses the smooth relation only; it does not implement endpoint contact helpers.
- Added typed deserialization regressions for distinct face members and curvature relations.

Shared helpers changed: legacy_body.rs, legacy_dress_up.rs, legacy_sketches.rs. Production change: design_history/sketch.rs (curvature projection).

## Candidate disposition

- `a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane` (history.rs:15149): Fixed reported duplicate-member decoding failure by distinct generated topology names; downstream behavior still requires CI.
- `a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane` (history.rs:15149): Fixed reported duplicate-member decoding failure by distinct generated topology names; downstream behavior still requires CI.
- `a_body_the_source_hides_stays_hidden_when_the_history_rebuilds_it` (history.rs:21915): Still open: body visibility or stored-state naming needs further audit; distinct member names alone do not prove the expected result.
- `a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies` (history.rs:15413): Still open: body visibility or stored-state naming needs further audit; distinct member names alone do not prove the expected result.
- `a_circle_keeps_its_closed_periodic_spline_hole` (history.rs:8512): Still open: explicit loop nesting/profile selection remains refused by the projector; round 3 corrected spline payload fields but does not establish this candidate passes.
- `a_clamped_nonperiodic_closed_spline_also_bounds_a_hole` (history.rs:8538): Still open: explicit loop nesting/profile selection remains refused by the projector; round 3 corrected spline payload fields but does not establish this candidate passes.
- `a_feature_pattern_names_its_seed` (history.rs:8039): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `a_mirror_of_a_draft_is_refused_by_name` (history.rs:26797): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `a_mirror_of_features_becomes_a_solidcraft_mirror` (history.rs:8721): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason` (history.rs:15149): Fixed reported duplicate-member decoding failure by distinct generated topology names; downstream behavior still requires CI.
- `additional_sketch_relations_keep_their_intent_and_cube_volume` (history.rs:13957): Still open: advanced planar relations fall back to native rows; typed relation translation and helper entities are required in both adapter and projector.
- `an_inventor_parts_hole_center_alignments_are_carried` (history.rs:20601): Still open: advanced planar relations fall back to native rows; typed relation translation and helper entities are required in both adapter and projector.
- `assembly::tests::a_repeated_component_carries_a_sketch_at_the_only_fitting_instance` (assembly.rs:6233): Still open: assembly sketch selection/placement needs a separate typed region and whole-sketch operand audit; no passing result is available.
- `assembly::tests::a_repeated_component_checks_every_curve_for_a_whole_sketch_selection` (assembly.rs:6288): Still open: assembly sketch selection/placement needs a separate typed region and whole-sketch operand audit; no passing result is available.
- `assembly::tests::a_repeated_component_uses_region_boundaries_to_place_a_sketch` (assembly.rs:6275): Still open: assembly sketch selection/placement needs a separate typed region and whole-sketch operand audit; no passing result is available.
- `body_mirrors_select_named_bodies_and_keep_the_plane` (history.rs:14532): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `body_patterns_resolve_generated_and_input_state_seeds` (history.rs:7347): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `body_patterns_use_names_assigned_by_earlier_features` (history.rs:7287): Fixed missing resolved-set adapter arm; remaining name resolution requires CI.
- `cc0_freecad_mirror_and_full_turn_match_recipe_volumes` (history.rs:7762): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products` (history.rs:7640): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `composite_mirrors_chain_multiple_reflections_and_circular_copies` (history.rs:7622): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `composite_mirrors_multiply_the_previous_instance_set_in_order` (history.rs:7496): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `design_history::pattern::generated_seed_tests::generated_body_seeds_keep_the_producer_state_and_dependency` (pattern.rs:1019): Still open: body visibility or stored-state naming needs further audit; distinct member names alone do not prove the expected result.
- `design_history::pattern::tests::seeds_the_mapper_cannot_repeat_are_stated_for_it_to_refuse` (pattern.rs:945): Still open: body visibility or stored-state naming needs further audit; distinct member names alone do not prove the expected result.
- `design_history::sheet::tests::options_rules_and_fixed_flat_patterns_are_not_silently_dropped` (tests.rs:97): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `drafts_require_selected_faces_on_the_target_body` (history.rs:26634): Fixed reported duplicate-member decoding failure by distinct generated topology names; downstream behavior still requires CI.
- `drafts_that_are_not_mapped_yet_are_refused_by_name` (history.rs:26634): Fixed reported duplicate-member decoding failure by distinct generated topology names; downstream behavior still requires CI.
- `freecad_periodic_spline_recipes_keep_their_history` (history.rs:8198): Still open: explicit loop nesting/profile selection remains refused by the projector; round 3 corrected spline payload fields but does not establish this candidate passes.
- `history::tests::inventor_flat_patterns_stop_the_history` (mod.rs:4325): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `later_body_mirrors_require_boolean_tools_to_be_retained` (history.rs:15545): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `later_patterns_can_select_a_whole_composite_mirror_result` (history.rs:7680): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `narrow_resumes_after_it_is_killed_without_repeating_finished_trials` (cli.rs:3386): Still open: CLI process interruption timing is outside the adapter/projector changes; requires a test machine.
- `nonuniform_spline_constraints_follow_chain_endpoints_and_fixed_pieces` (history.rs:8359): Partly fixed: curvature now survives adapter and projector. Still open: coincident_loci and tangent_loci require explicit endpoint helper entities and contact operands.
- `nonuniform_spline_projected_copies_keep_every_control_point` (history.rs:8403): Still open: advanced planar relations fall back to native rows; typed relation translation and helper entities are required in both adapter and projector.
- `opening_the_spline_does_not_infer_a_hole` (history.rs:8601): Still open: explicit loop nesting/profile selection remains refused by the projector; round 3 corrected spline payload fields but does not establish this candidate passes.
- `partial_circular_patterns_include_both_ends` (history.rs:8087): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `path_patterns_use_mapped_sketch_curves_and_arc_length_spacing` (history.rs:7886): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `pattern_refusals_identify_the_unrepresentable_option` (history.rs:7953): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `patterns_refuse_unnamed_bodies_and_excessive_rectangular_products` (history.rs:8018): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `regular_explicit_pattern_locations_map_to_spacing_and_span` (history.rs:7401): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `shape_ended_extrudes_refuse_multiple_target_faces` (history.rs:13119): Fixed reported duplicate-member decoding failure by distinct generated topology names; downstream behavior still requires CI.
- `solver_only_sketch_relations_are_counted_without_flattening` (history.rs:14258): Still open: activity, virtual-space and solver-only refusal metadata are not carried through planar constraint translation.
- `spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency` (history.rs:22565): Still open: spatial relation operand translation needs audit beyond the existing point-distance conversion.
- `static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations` (history.rs:14177): Still open: advanced planar relations fall back to native rows; typed relation translation and helper entities are required in both adapter and projector.
- `tests::sketch_constraints_keep_their_evaluated_dimensions` (tests.rs:444): Still open: FreeCAD parameter script assertion is outside this change; requires writer-path review.
- `two_linear_stages_become_a_rectangular_pattern` (history.rs:7433): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals` (history.rs:7992): Still open: feature availability, input body naming or mixed seed refusal remains unverified. Distinct topology picks address member collisions only; no expectation was relaxed.
- `virtual_relations_are_counted_and_inactive_or_disabled_relations_are_quiet` (history.rs:14354): Still open: activity, virtual-space and solver-only refusal metadata are not carried through planar constraint translation.

## Validation

- `cargo fmt --all`: passed.
- `git diff --check`: passed.
- Cargo builds, typed regression tests, all 48 candidate tests and SolidCraft round trips: not run, as required by the lane brief. CI must validate these changes.

This is a partial implementation. The open items above have not been resolved, and none is claimed to be already covered by round 3 without runtime evidence.
