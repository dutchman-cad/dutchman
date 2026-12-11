# Switch round 8: pattern lane

Grouped from the assigned TSV by test family, with the supplied CI log refusal text inspected separately. Counts cover all 23 assigned tests; these are source diagnoses, not fresh test results.

| Cluster | Count | Cause / disposition |
|---|---:|---|
| Sketch copy relations | 1 | Adapter falls back to native for projected_copy and static sketch patterns; neutral relation support is still needed. Blocked: outside pattern feature mapping. |
| Blend projection | 10 | Generated entity picks from legacy_dress_up do not satisfy ops.rs blend_edges whole-edge check. Production blend code is explicitly off limits. Unsupported dimensions also fall back to native. |
| Pattern fixtures and native mirror | 12 | Synthetic patterned() round-tripped the seed through a partial legacy adapter. Append directly to the design timeline instead. Native FreeCAD mirror remains to diagnose in CI. |

## Change and expected flips

The synthetic pattern helper now appends its typed operation to the existing design timeline. It preserves seed features, sketches, evaluations and timeline prefixes verbatim. A regression checks those invariants and the original 3-of-3 rebuild expectation. No expected values changed. This removes the adapter reconstruction as a possible cause of the seed-order failures; without a fresh execution, it does not establish that reconstruction was the sole cause.

Candidate flips: the synthetic pattern tests listed below. Native FreeCAD mirror conversion uses a decoder directly and is not fixed by this fixture change. Blend and sketch-relation tests remain blocked on the causes above.

## Assigned tests

### Sketch copy relations

- static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations

### Blend projection

- closed_circle_blends_keep_older_targets_and_non_circular_curves_refused
- blends_select_symmetric_edges_by_their_own_input_geometry
- blends_without_a_solidcraft_to_replay_the_history_are_refused
- a_replay_that_runs_out_of_time_refuses_the_blend
- blends_refuse_missing_foreign_or_ambiguous_input_geometry
- blends_refuse_unsupported_dimensions
- a_chord_length_fillet_maps_to_solidcraft_s_chord_style
- a_fillet_remains_mapped_when_standing_up
- a_host_evaluator_proves_a_blend_and_verifies_the_fixture
- a_prefix_inside_the_source_shape_is_not_kept_when_only_a_blend_follows

### Pattern fixtures and native mirror

- regular_explicit_pattern_locations_map_to_spacing_and_span
- two_linear_stages_become_a_rectangular_pattern
- composite_mirrors_multiply_the_previous_instance_set_in_order
- composite_mirrors_chain_multiple_reflections_and_circular_copies
- composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products
- cc0_freecad_mirror_and_full_turn_match_recipe_volumes
- pattern_refusals_identify_the_unrepresentable_option
- unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals
- patterns_refuse_unnamed_bodies_and_excessive_rectangular_products
- a_feature_pattern_names_its_seed
- partial_circular_patterns_include_both_ends
- a_mirror_of_features_becomes_a_solidcraft_mirror

## Verification

No cargo build or tests run, as required by the brief; GitHub CI must run the history integration tests and the new fixture regression. Formatting and whitespace checks are recorded in the lane final response. No prohibited production files edited.
