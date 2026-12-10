# Loft, sweep, spatial, and sheet fixture translation

Implementation is partial and untested by cargo. No assertion or existing test was weakened or removed.

Added `legacy_sweeps.rs`, with an additive module hook and fallback dispatch in
`legacy.rs`. Sweep profiles, ordered path/guide selections, fractions, orientation,
twist, scaling and transitions now use design operands. Loft sections, endpoint
points, rails and shape controls use design operands. Sketch-profile helices carry
axis frames, hand and the three dimension laws; cone angles remain stated for the
projection's specific refusal. Post-process fixture definitions expose their enclosed
operation. Contour flanges carry profile chains, span, one-sided thickness and bend
radius; edge flanges carry historical input edge identities and dimensions. Historical
input topology is moved into design. Spatial arenas are retained with owners, free
bounded carriers and basic binary constraints. The spatial projection reads bounded
lines, circular arcs and untrimmed NURBS without sampling.

Added schema-deserialization regression tests for sweep, loft and spatial line
payloads. These have not been executed. Standalone rustfmt parsing and --check
passed on the three changed Rust files. Cargo was not invoked, per the brief.

## Remaining work

Generated coils still need translation and projection. Legacy attached plates and
bends do not correspond directly to cadmpeg's neutral line bend and still need an
explicit representation. Advanced loft section conditions, spatial constraint
contacts/dimensions/Include derivations, spatial profiles, signed/reversed helix
travel and parameter binding need further work. Unsupported selections can still
fall back to native. Tests below are affected cases, not passing-test claims.

## CI failure inventory by affected family

### Lofts

Added section/profile/point and guide translation; advanced conditions and historical sections remain.

- `a_loft_along_a_guide_rail_keeps_its_rail`
- `a_loft_between_sketch_profiles_becomes_a_solidcraft_loft`
- `a_loft_inside_an_assembly_keeps_its_own_sketches`
- `a_loft_rail_of_edges_is_refused`
- `a_loft_section_of_several_faces_is_refused`
- `a_loft_section_taking_several_loops_of_its_sketch_is_refused`
- `a_loft_section_that_is_a_historical_face_waits_for_the_replay_that_proves_it`
- `a_whole_sketch_loft_rail_is_its_one_curve`
- `an_ordinary_loft_refusal_keeps_its_reason_with_a_stored_result`
- `generated_loft_apex_names_do_not_shadow_source_features`
- `loft_sections_in_one_sketch_keep_their_selected_regions`
- `loft_settings_audit_preserves_source_order_and_two_section_mode`
- `lofts_solidcraft_would_build_differently_flatten_the_history`
- `native_loft_profiles_name_the_missing_section_geometry`
- `resolved_loft_point_ends_become_sketch_points`
- `ruled_and_surface_lofts_map_to_what_solidcraft_builds`
- `solidcraft_loft_volume_control_for_issue_792`

### Sweeps

Added profile/path, controls, guide and extent translation; generated sections and unsupported selections remain.

- `a_single_curve_whole_sketch_maps_as_a_sweep_path`
- `a_spatial_sketch_becomes_a_3d_sketch_and_a_sweep_follows_its_curves`
- `a_sweep_along_a_curve_a_spatial_sketch_could_not_carry_stops_the_history_there`
- `a_sweep_along_sketch_curves_becomes_a_solidcraft_sweep`
- `a_sweep_along_the_3d_curves_of_an_unresolved_sketch_still_maps`
- `a_sweep_guide_rail_keeps_its_sketch_and_curve_selection`
- `a_sweep_inside_an_assembly_keeps_its_own_sketches`
- `a_sweep_selecting_spatial_curves_by_native_records_is_a_precise_reason`
- `before_0_44_a_sweep_along_an_unresolved_sketch_keeps_the_original_geometry`
- `conical_helical_sweeps_name_the_missing_solidcraft_option`
- `guide_rails_cannot_be_combined_with_sweep_options`
- `helical_sweeps_block_history_for_the_compatibility_floor`
- `helical_sweeps_keep_the_profile_axis_law_hand_and_operation`
- `nonuniform_spline_sweep_paths_expand_the_source_curve`
- `split_object_ends_round_trip_like_one_symmetric_sweep`
- `sweep_options_keep_their_units_and_result_mode`
- `sweeps_solidcraft_would_build_differently_flatten_the_history`
- `topological_closed_sweep_paths_keep_the_traversal_refusal`

### Spatial sketches

Added arena transfer and bounded curve projection; advanced constraints and Include remain.

- `a_later_unresolved_sketch_is_reported_without_losing_the_prefix`
- `a_spatial_sketch_becomes_a_3d_sketch_and_a_sweep_follows_its_curves`
- `a_sweep_along_a_curve_a_spatial_sketch_could_not_carry_stops_the_history_there`
- `a_sweep_along_the_3d_curves_of_an_unresolved_sketch_still_maps`
- `a_sweep_selecting_spatial_curves_by_native_records_is_a_precise_reason`
- `an_unresolved_sketch_is_a_named_loss_and_the_extrude_using_its_curves_still_maps`
- `an_unresolved_sketch_keeps_an_unused_3d_sketch_as_reference_geometry`
- `before_0_44_a_sweep_along_an_unresolved_sketch_keeps_the_original_geometry`
- `circles_points_and_unmappable_geometry_in_a_spatial_sketch_are_reported`
- `spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency`
- `spatial_044_extrudes_require_a_planar_loop_and_source_proof`
- `spatial_044_extrudes_use_host_measurements_without_profile_inference`
- `spatial_044_independent_sketches_survive_an_earlier_blocker`
- `spatial_044_older_targets_keep_the_legacy_sketch_bytes`
- `spatial_hole_arrays_refuse_unproven_entries_and_unsupported_placements`
- `spatial_holes_keep_their_entry_position_and_inward_direction`

### Sheet metal

Added contour/edge flange operands and topology transfer; attached plate/bend correspondence remains.

- `a_base_flange_becomes_a_solidcraft_sheet_under_a_rule_of_its_thickness`
- `a_plate_attached_along_two_edges_is_one_flange_on_both`
- `a_plate_starting_at_the_outer_face_is_the_same_edge_flange`
- `an_attached_plate_and_its_bend_become_one_edge_flange`
- `an_attached_plate_that_is_not_a_plain_edge_flange_is_refused`
- `attached_plates_accept_explicit_single_base_profile_selections`
- `attached_plates_name_base_profiles_that_cannot_be_proven`
- `attached_plates_name_curved_base_profiles_and_thickness_edge_picks`
- `attached_plates_refuse_unproven_nonrectangular_base_picks`
- `attached_plates_use_the_actual_concave_base_edge_on_either_face_and_winding`
- `contour_flanges_keep_arc_entities_in_source_order`
- `contour_flanges_keep_the_open_section_bend_rule_and_signed_travel`
- `contour_flanges_report_unexpressible_sections_and_keep_the_source_geometry`
- `edge_flanges_pick_their_own_input_edges_and_keep_dimensions`
- `edge_flanges_refuse_bases_without_a_proven_rectangular_body`
- `edge_flanges_refuse_final_body_edge_selections`
- `edge_flanges_refuse_unproven_picks_and_unexpressible_options`
- `translated_attached_plates_keep_rectangular_and_concave_base_edges`

### Coils

Added sketch-profile helical translation; generated coils and signed/reversed travel remain.

- `a_tilted_coil_profile_is_moved_with_a_note_and_an_axial_one_is_untouched`
- `coils_become_solidcraft_coils`
- `coils_map_signed_extents_and_reverse_the_axis_and_turning_flag_together`
- `coils_solidcraft_cannot_build_flatten_the_history`
- `conical_helical_sweeps_name_the_missing_solidcraft_option`
- `helical_sweeps_block_history_for_the_compatibility_floor`
- `helical_sweeps_keep_the_profile_axis_law_hand_and_operation`

