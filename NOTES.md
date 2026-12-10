# Face extent lane

Changes are uncommitted. No Rust builds or tests ran, as required by the brief.

Trace: history.rs::face_ended_extrude clones the cube extrusion, changes its
start/end, and reads it through legacy::from_str. legacy::extrude/side_end now
encode final face operands at Current, while Historical operands remain at Input.
Previously the projector required input topology even for final geometry; a later
model-view edit could then re-encode the refused projection as native. Current
face extents now reach the existing SolidCraft earlier-body placement proof.
No final geometry fallback was added to historical selections.

Shape targets without offsets retain ToShape; face ends explicitly carry their
offset and retain ToFace. Unread/native/empty/multiple current picks reach the
mapper so it can keep its specific negative reasons. Constructed start/end planes
retain their resolved frame and reject dependent constructions.

Shared changes are limited to extent.rs and extrusion dispatch in ops.rs;
legacy.rs changes are limited to extrusion extent operands. No golden, placement
or history expectations changed. The core object-limit unit expectation now reads
target rather than face because a geometry limit without offset projects ToShape.
New source tests cover current vs historical selection and constructed planes.

Remaining implementation: a plane originally marked source=face_surface loses
that provenance when converted to a resolved free construction. It cannot safely
be inferred from a coincident plane. The typed fixture needs a face-derived plane
construction and corresponding projector support before that case is fixed.

Per-test status below is source analysis, not a passing-test claim.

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
| `plane_ended_extrudes_after_bodies_end_on_a_face_surface` | Blocked: face_surface provenance needs a face-derived construction, described above. |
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

Validation: cargo fmt --all and git diff --check passed. Changelog checker
passed before adding this fragment; rerun listed below. No buildq job started.
CI must compile the added source tests and adapter schema tests and run all 22
listed history cases. The face_surface case still requires implementation.
