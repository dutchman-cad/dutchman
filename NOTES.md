# Hole lane

Scope: supplied 14 history failures on cadmpeg 20300339a8. Changes are uncommitted.
No tests were run: the brief explicitly prohibits test execution on this machine.
This is not a claim that all 14 failures are repaired.

## Changes

The Hole fixture adapter represents an axis placement as a point constrained
coincident to a built, resolved axis, without inventing an entry point. Directed
placements keep a resolved point and an axis witness for their own direction.
The Hole projector carries these into the existing mapper, which still proves
entry intersections, historical-cylinder radii, and matching array directions.
Additional axis constraints/steps are refused. Empty placement lists retain the
existing size refusal. The fixture adapter accepts feature_input, which is
fixture-side evidence installed in the topology arena separately.

Resolved start-face identities that belong to the consumer's input topology now
project as historical faces; identities outside that topology still take the
existing final-face proof path. No shared helper changed. No writer version gate
or golden expectation changed.

The adapter also carries through_next, to_vertex and to_shape end categories
through design limits so the mapper can retain its named refusals. The latter
two use unresolved constructions, not manufactured target geometry.

## Per-test audit (all in history.rs; outcomes require CI)

| Test | Change or remaining work |
| --- | --- |
| an_empty_base_region_does_not_consume_an_import_name | based_cube uses holed_cube's sketch positions; existing sketch Hole encoding is present. No additional cause established from static inspection; still needs CI. |
| an_omitted_base_region_does_not_discard_history_or_shift_body_colours | Same based_cube/sketch Hole path; still needs CI. |
| a_hole_that_is_not_along_a_radius_of_its_historical_cylinder_says_so | Axis encoding/projection and historical start-face membership repair; radius/intersection refusals stay in the existing mapper. |
| a_through_all_hole_proves_a_whole_region_extrusion_cap | Axis encoding/projection repairs the lost Hole operand; existing cap proof still distinguishes the 8 mm negative case. |
| holes_refuse_unproven_faces_and_unsupported_geometry | Axis and historical entry paths repaired. Remaining: native to_face selection and offset encoding still return None in adapter; those refusal cases are not repaired. |
| native_threads_and_exit_treatments_are_refused | Remaining: native_thread construction and exit treatment still return None in adapter. Need faithful design encoding that retains these named refusals. |
| spatial_hole_arrays_refuse_unproven_entries_and_unsupported_placements | Each direction, mixed axis/directed entries, and empty arrays now survive adapter encoding. Remaining: simultaneous sketch profile and placements still returns None; its specific refusal is not repaired. |
| unsupported_hole_forms_have_specific_reasons | Partial counterbore/countersink and counterdrill already have typed encodings. Remaining: unresolved entry form still returns None; its specific refusal is not repaired. |
| unsupported_hole_ends_have_specific_reasons | through_next/to_vertex/to_shape encoding added; existing next/last/unread encoding retained. Remaining: offset_from_face still returns None; full matrix not repaired. |
| a_base_feature_is_imported_where_it_stands_in_the_timeline | Existing based_cube/sketch Hole path; no additional cause established; needs CI. |
| a_base_feature_imports_its_own_body_when_the_source_keeps_it | Same sketch Hole path; needs CI. |
| a_base_feature_proven_to_hold_no_bodies_builds_nothing | Same sketch Hole path; needs CI. |
| a_resolved_selection_of_a_captured_base_body_is_not_ambiguous | Same sketch Hole path; needs CI. |
| a_hole_on_a_face_the_box_primitive_lacks_still_refuses | Existing sketch Hole path and face proof; no additional cause established; needs CI. |

## Validation

Added source regressions for unresolved axis entry intersections, distinct directed
locations, and refusal of extra axis steps. Added adapter regression with typed
Hole deserialization. Still to run: these source/adapter regressions and all 14
listed history tests in CI, including negative refusal matrices. No buildq job
started or queued. Formatting and whitespace checks are recorded in the lane's
final response.
