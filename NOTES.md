# Switch round 8: sw8-other

All 58 assigned tests grouped by `.lane/cluster.py` (fixture family, first panic, and source inspection). Counts describe the old failure list, not a fresh run.

| Count | Shared cause / ownership |
|---:|---|
| 12 | Sketch selection, construction and constraints |
| 8 | History prefix and verification (protected Context / mod.rs) |
| 8 | Design projection, native refusal and profile proof |
| 6 | Primitive and coil fixture adaptation |
| 5 | Sheet operands missing from design schema |
| 5 | Hole fields / feature position |
| 3 | Native fallback refusal / modify options |
| 3 | Producer result and body naming |
| 3 | Feature-profile proof (protected face_profile.rs) |
| 2 | Drafted extent operands missing in projection |
| 2 | Pattern seed / compatibility |
| 1 | Symmetric unbounded extent (fixed) |

## Implemented

`extent::extrude` now projects a between span with two through-all ends as symmetric through-all. The adapter explicitly encodes the symmetric legacy extent as these two ends; both ends are unbounded in the design layer. The previous two-sided row reached the writer's normalization and became positive. No expected values changed. Expected flip: `a_symmetric_through_all_extent_is_mapped`. Added a core regression that also checks one unbounded end stays one-sided in both directions.

## Second pass

These are this lane's tests; no other lane owns the remaining clusters below.
No test expectations have changed.

Implemented, pending CI:
- Keep outer and hole boundaries separately in the sketch view and calculate selected-region indices across all rings. Regression covers an annulus followed by a separate disc, including reversed hole edges. Expected flips: `selected_regions_resolve_their_shared_circle_before_choosing_points`, `native_selections_resolve_one_even_odd_region`, `listed_concentric_profiles_with_a_thin_gap_are_one_annulus`. Trimmed interval proof still needs work.
- Carry textual native sketch-selection candidates with their explicit sketch carrier, and entity candidates as entity picks, rather than replacing the entire operation with native. Expected flips: `an_open_selected_curve_candidate_can_fall_back_to_a_confirmed_carrier`, `an_inferred_partial_profile_needs_known_bodies_at_its_own_source_state`, `a_profile_region_is_inferred_when_only_one_candidate_measures_as_the_source`, `an_annulus_disc_and_remote_region_cannot_claim_uniqueness_from_shared_centroids`, `an_incomplete_alternative_cannot_make_a_matching_region_look_unique`. These continue through the existing writer proof; no verification gate changed.
- Correct the planar wrapper when adapting a feature profile to the producer's sketch.
- Do not give unused retained sketches an unrelated primitive owner. Expected flips: `spheres_and_tori_become_solidcraft_primitives`, `placed_cylinders_and_cones_become_solidcraft_primitives`, `boxes_along_the_model_axes_become_solidcraft_boxes`. The old regression checked only the timeline; it now also checks the sketch arena.
- Read the explicit design edit in `a_design_extent_the_design_leaves_unstated_is_refused_not_guessed` directly, so the legacy adapter cannot restore the removed operand from stale model rows. Expected refusal unchanged; requires CI confirmation.

Unfinished unprotected work (not delegated):
- Sketch construction/atomic-region selection and trimmed intervals; repeated and signed-axis dimensions; spline fixed/projected constraints.
- Coil fixture representation and projection (three tests); this pass does not implement coils.
- Sheet operands and their named refusals (five tests). No schema-gap assertion or expectation change made without a complete operand derivation.
- Hole fields/feature positions (five tests).
- Native fallback/modify-option refusals (three tests), plus first-feature projection refusal and stale model-history test.
- Producer result/body naming (three tests), drafted extent operands (two), pattern seed/compatibility (two).
These remain implementation work, not a machine-slot blocker. The acceptance criterion for all unprotected clusters is not yet met.

## needs protected files

No protected file was edited. Exact requirements for the eleven protected tests:

| Test | Required protected change |
|---|---|
| `transition_geometry_unchanged_leaves_out_an_unmappable_cut_and_continues` | Context/mod.rs must compare the cut's input/output captured states, omit only a proven unchanged cut, and continue mapping subsequent features. |
| `transition_geometry_absent_still_blocks_an_unmappable_cut` | Context must retain the original profile-selection refusal when transition geometry is absent; never infer unchanged geometry. |
| `transition_geometry_changed_still_blocks_an_unmappable_cut` | Context must retain the profile-selection refusal when the captured transition changes geometry. |
| `partial_history_appearance_bindings_reach_the_visible_original` | Context/mod.rs must bind appearance to the visible imported remainder rather than a hidden/suppressed editable prefix. |
| `partial_history_is_independent_of_the_native_source_format` | Context/mod.rs must preserve the same partial prefix and feature ordering across source formats. |
| `overlapping_crossing_curves_keep_the_refusal` | Context/mod.rs must discard an unprovable prefix and retain the original import plus reference sketch with the expected visibility. |
| `checkpoint_backoff_keeps_three_edits_before_the_fourth_difference` | Context/mod.rs must back off to the latest verified checkpoint and keep the three matching edits. |
| `a_complete_replay_difference_checks_checkpoints_before_discarding_the_prefix` | Context/mod.rs must try captured prefix checkpoints after full replay differs, before discarding the prefix. |
| `feature_profiles_still_compare_the_selected_area_with_the_source_cap` | face_profile.rs must compare the selected region's area against the source cap and refuse a mismatch. |
| `feature_profiles_keep_original_geometry_for_targets_before_045` | face_profile.rs must retain its existing version gate and original geometry on older targets. |
| `feature_profiles_do_not_treat_reference_axes_as_profile_geometry` | face_profile.rs must exclude reference axes from the profile-area proof. |

## Validation

No cargo build or tests run, as instructed. CI must run the assigned history tests and new adapter/core regressions. `cargo fmt --all --check`, `git diff --check`, and `python3 scripts/changelog.py check` pass. No buildq job is running.

## Assigned tests by cluster

### Sketch selection, construction and constraints (12)

- `fixed_curves_hold_the_radius_and_ellipse_radius_dimensions_use_the_minor_radius`
- `signed_axis_dimensions_keep_their_expression_and_drive_positive_magnitudes`
- `a_selected_crossed_loop_maps_to_its_atomic_regions`
- `curves_bounding_no_profile_a_feature_uses_are_written_as_construction`
- `trimmed_annulus_narrower_than_merged_boundary_displacement_is_refused`
- `selected_regions_resolve_their_shared_circle_before_choosing_points`
- `a_loop_no_feature_takes_is_written_as_construction`
- `loops_that_share_part_of_an_edge_are_named_by_points`
- `native_selections_resolve_one_even_odd_region`
- `listed_concentric_profiles_with_a_thin_gap_are_one_annulus`
- `nonuniform_spline_constraints_follow_chain_endpoints_and_fixed_pieces`
- `nonuniform_spline_projected_copies_keep_every_control_point`

### History prefix and verification (protected Context / mod.rs) (8)

- `transition_geometry_unchanged_leaves_out_an_unmappable_cut_and_continues`
- `transition_geometry_absent_still_blocks_an_unmappable_cut`
- `transition_geometry_changed_still_blocks_an_unmappable_cut`
- `partial_history_appearance_bindings_reach_the_visible_original`
- `partial_history_is_independent_of_the_native_source_format`
- `overlapping_crossing_curves_keep_the_refusal`
- `checkpoint_backoff_keeps_three_edits_before_the_fourth_difference`
- `a_complete_replay_difference_checks_checkpoints_before_discarding_the_prefix`

### Design projection, native refusal and profile proof (8)

- `an_open_selected_curve_candidate_can_fall_back_to_a_confirmed_carrier`
- `an_inferred_partial_profile_needs_known_bodies_at_its_own_source_state`
- `a_design_history_stops_at_a_first_feature_that_is_not_projected`
- `a_design_extent_the_design_leaves_unstated_is_refused_not_guessed`
- `projection_leaves_a_document_with_model_history_alone`
- `a_profile_region_is_inferred_when_only_one_candidate_measures_as_the_source`
- `an_annulus_disc_and_remote_region_cannot_claim_uniqueness_from_shared_centroids`
- `an_incomplete_alternative_cannot_make_a_matching_region_look_unique`

### Primitive and coil fixture adaptation (6)

- `spheres_and_tori_become_solidcraft_primitives`
- `placed_cylinders_and_cones_become_solidcraft_primitives`
- `boxes_along_the_model_axes_become_solidcraft_boxes`
- `coils_become_solidcraft_coils`
- `coils_map_signed_extents_and_reverse_the_axis_and_turning_flag_together`
- `coils_solidcraft_cannot_build_flatten_the_history`

### Sheet operands missing from design schema (5)

- `hems_explain_the_form_or_dimension_that_cannot_be_expressed`
- `translated_attached_plates_keep_rectangular_and_concave_base_edges`
- `attached_plates_accept_explicit_single_base_profile_selections`
- `attached_plates_name_base_profiles_that_cannot_be_proven`
- `attached_plates_name_curved_base_profiles_and_thickness_edge_picks`

### Hole fields / feature position (5)

- `counterbores_and_countersinks_keep_their_entry_dimensions`
- `bounded_entry_recess_points_follow_the_existing_version_gate`
- `a_plain_drilled_form_keeps_its_angle_and_shoulder_depth`
- `entry_recesses_write_flat_tips_only_for_new_targets`
- `a_drilled_form_keeps_its_included_angle_and_shoulder_depth`

### Native fallback refusal / modify options (3)

- `a_design_cadmpeg_decodes_no_feature_of_is_a_stop_not_a_design_without_history`
- `unsupported_modify_options_explain_what_stops_history`
- `a_native_feature_named_as_built_still_stops_history`

### Producer result and body naming (3)

- `booleans_map_target_tools_operation_and_retention`
- `generated_combine_tools_require_a_single_declared_producer_result`
- `through_all_cuts_accept_unique_generated_result_bodies`

### Feature-profile proof (protected face_profile.rs) (3)

- `feature_profiles_still_compare_the_selected_area_with_the_source_cap`
- `feature_profiles_keep_original_geometry_for_targets_before_045`
- `feature_profiles_do_not_treat_reference_axes_as_profile_geometry`

### Drafted extent operands missing in projection (2)

- `unsupported_end_combinations_keep_specific_refusals`
- `multi_side_tapers_require_052_and_preserve_travel`

### Pattern seed / compatibility (2)

- `full_turn_endpoints_keep_only_distinct_instances`
- `compatibility_floor_blocks_composite_chains_but_keeps_single_stages`

### Symmetric unbounded extent (fixed) (1)

- `a_symmetric_through_all_extent_is_mapped`
