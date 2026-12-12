# Non-history migration follow-up

Source review only. No tests or builds were run; this lane prohibits cargo except fmt.
The prior lane's full notes and saved panic excerpts were read. No edits were made
in crates/dutchman-solidcraft/tests/common or topological_edges.rs.

## Historical metadata: partially addressed, blocked

`dutchman-core assembly::tests::historical_face_metadata_carries_the_sketch_and_preserves_the_face_fallback`:
The test wrote historical_face_sketch/profiles into model.features, which is a
projection discarded by ir_wire::from_value. It now authors the existing typed
text source settings on the design extrusion instead. Assertions are unchanged.

A second cause remains: repeated_sketch_part turns historical_faces into an empty
native target. design_history/ops.rs::native_profile requires a native target
containing value.kind=text and the serialized historical operand (its own unit
example still uses codec/value). The previous lane reports that this codec/value
payload was removed from the pinned native-target schema and replaced it with an
empty unread target. That loses the original state, face and fallback names. The
final assertion still requires that exact operand. This lane cannot establish a
supported replacement from the checked-in schema examples. Per the brief's stop
rule, the expectation is preserved; no passing result is claimed. The metadata
edit alone does not fix the test.

## Native helper group: blocked

The current helpers.rs reads native CC0 recipes; it does not construct a design
arena with a missing sketch_entities field. The saved failures are instead:

- unused_coordinate_system_does_not_flatten_a_pad: datum_frame is Blocked.
- a_point_used_by_a_resolved_coordinate_system_keeps_history: datum status differs.
- used_point_reports_the_missing_dependent_placement: NotNeeded instead of Blocked.
- used_subshape_binder_reports_missing_source_geometry: no DatumReference outcome.
- shape_binder_source_plane_is_carried_in_the_attached_sketch: mapping is refused.

Projection currently emits empty dependencies unless an operation mapper supplies
them. datum::project returns only resolved geometry, with no dependency list;
helpers::map relies on dependency/reference edges to detect consumers. Datum
native options are also refused except for specific Creo and Fusion provenance.
Binder operations have no equivalent projection established here. Correcting
these requires the actual design dependency/binder contract, not adding an empty
arena to these tests or relaxing their statuses. No native bytes were decoded here.

## Appearance and STEP naming group: blocked

- dutchman::appearance_losses::appearance_causes_are_counted_without_design_identifiers:
  saved unwritable case reports appearance.other three times rather than two
  unwritable-body losses.
- dutchman-solidcraft::assembly::an_unwritable_sibling_keeps_the_written_bodys_appearance:
  saved STEP diagnostic is shell-omitted-unclassified-face.
- saved_wire_edges_keep_the_solid_appearance_in_each_placement and
  saved_wire_edges_keep_the_solid_bodys_original_name: explicit body_names remain.

faces::import_names already handles wire bodies, empty shell membership and
per-body STEP probing, preserving STEP product names through default_bodies.
The saved failure indicates the encoder's shell classification contract also
changed. There is insufficient evidence here to change that writer policy or
synthetic shell classification safely. Expectations are unchanged.

## CLI group: prior patch, verification outstanding

The saved failures for an_unchecked_partial_history_names_no_verify_only_when_it_was_passed,
low_memory_keeps_editable_history_unverified_and_the_original_shape_visible,
narrow_finds_the_first_failing_feature_and_says_each_step,
narrow_resumes_after_it_is_killed_without_repeating_finished_trials and
narrow_survives_a_feature_that_crashes_or_hangs_the_converter all follow the
FreeCAD Pad loop-nesting refusal. The previous lane patched alternate nesting;
no new failure output is available. These five tests still require CI verification.

## Checks

cargo fmt --all --check passed after the metadata edit.
No buildq job was started. All named tests above still need CI execution.
This is a partial change, not completion of the remaining failure groups.
