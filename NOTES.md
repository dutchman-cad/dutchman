# Face-derived extent planes

Implemented the remaining face_surface provenance gap from the face-extent lane.
The synthetic adapter now carries an explicitly supplied face as a whole-plane
coincident construction input, anchored at the consuming feature input state.
The face references the body-producing feature and resolves in the stored input
topology. The projector accepts this narrow construction and restores the existing
SolidCraft face-surface termination, retaining the source frame and pick point.
Free planes retain their existing distance and version-gate behavior.

Production source unit tests cover provenance, frame retention, input resolution,
extra constraints, post steps and configured results. History fixture adds the
explicit face input and its stored topology. No expectations changed. Plane starts
continue to use the resolved frame, as before; no start provenance is needed.

The following inherited test inventory records implementation status, not passing
test results. Other face-extent paths are unchanged by this lane.

| Test | Change / remaining work |
| --- | --- |
| `plane_started_extrudes_start_at_the_plane_offset` | Implemented: typed constructed start/end plane; existing blind-distance and release/refusal checks retained. CI required. |
| `a_face_at_an_angle_to_the_sketch_is_gated_to_solidcraft_0_44` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `analytic_terminal_bands_keep_exact_carriers_trims_and_target_gates` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `a_later_face_end_can_select_the_first_half_of_a_split_extrude` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `circular_extent_faces_preserve_geometry_on_older_targets` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `circular_extent_faces_use_the_earlier_bodys_placement` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `classified_circular_extent_faces_use_the_outer_trim` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `face_selections_that_cannot_be_placed_stop_the_history` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `nonplanar_extent_starts_keep_a_named_reason` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `planar_circular_and_mixed_boundaries_supply_extent_picks` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `plane_ended_extrudes_after_bodies_end_at_a_blind_distance` | Implemented: typed constructed start/end plane; existing blind-distance and release/refusal checks retained. CI required. |
| `plane_ended_extrudes_after_bodies_end_on_a_face_surface` | Implemented here: adapter carries a coincident face construction at Input with an explicit body feature result and face identity; projector validates input membership and restores source=face_surface. CI required. |
| `plane_ended_extrudes_after_bodies_name_the_release_for_older_targets` | Implemented: typed constructed start/end plane; existing blind-distance and release/refusal checks retained. CI required. |
| `plane_ended_extrudes_after_bodies_refuse_a_plane_behind_the_start` | Implemented: typed constructed start/end plane; existing blind-distance and release/refusal checks retained. CI required. |
| `resolved_curved_ends_use_interior_surface_picks_and_keep_the_version_gate` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `resolved_face_ends_and_starts_use_solidcraft_picks` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `shape_ended_extrudes_name_unresolved_targets` | Implemented: typed ToGeometry without offset projects ToShape, retaining unresolved/multiple target refusal. CI required. |
| `shape_ended_extrudes_refuse_multiple_target_faces` | Implemented: typed ToGeometry without offset projects ToShape, retaining unresolved/multiple target refusal. CI required. |
| `shape_ended_extrudes_use_the_resolved_planar_face` | Implemented: typed ToGeometry without offset projects ToShape, retaining unresolved/multiple target refusal. CI required. |
| `two_sided_plane_ended_extrudes_after_bodies_end_at_a_blind_distance` | Implemented: typed constructed start/end plane; existing blind-distance and release/refusal checks retained. CI required. |
| `unresolved_circular_trims_keep_a_named_reason` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |
| `slanted_face_starts_and_ends_map_only_on_supported_targets` | Implemented: current face extent picks reach existing geometry/trim/placement/release checks; historical picks retain input membership. CI required, including negative reasons. |


Validation: no tests or builds run, as requested. CI must compile and run the
new core source test and the listed history tests, including their exact negative
refusal assertions. Formatting and diff checks are reported in the final response.
