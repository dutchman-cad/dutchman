# cadmpeg main CI migration notes

This change addresses shared wire/fixture failures against cadmpeg 20300339a8.
No cargo commands were run, as required by the lane brief. Fixes below are
source-reviewed, not confirmed passing. All original assertions remain enabled.
The remaining failures are explicitly unresolved; this is not a claim that the
full CI job now passes.

## Causes and fixes

- Evaluation geometry → the test adapter's `stored_outputs` whitelist discarded
  `subds` and procedural arenas. Preserve the complete geometry object and fill
  absent historical snapshot arenas with empty arrays, keeping supplied records.
  File: `crates/dutchman-solidcraft/tests/common/legacy_sketches.rs`.
  Added a typed StateDelta round-trip regression. Production `ir_retain.rs` and
  `hidden.rs` already include these arenas; no production arena deletion found.
- Legacy body/face/edge picks → removed PickTarget variants. Use native picks
  with distinct synthetic native names and explicit typed resolved entities.
  Files: `legacy_body.rs`, `legacy_dress_up.rs`, `legacy_sweeps.rs` in the same directory.
  The existing typed-operation tests continue to check these translations.
  Production projection of these resolved picks still needs migration (see below).
- Preservation fixture → its replacement design object omitted required arenas.
  State all empty arenas in `legacy.rs`; keep the preservation assertion.
- Sweep fixture identity → SketchId now requires the design-qualified identity;
  use `test:design:sketch#1` and qualify the synthetic feature ID likewise.
- Scope ordering → `sort_arenas` sorted only rows with `id`, but design scopes
  use `definition`. Sort scopes by that key. File:
  `crates/dutchman-core/src/ir_wire.rs`. Added an ordering regression that also
  checks timeline member order stays unchanged. Removed indexing in its sorts.

## Remaining limitations

- Assembly placement and sketch ownership failures need independent production
  fixes; changing expected transforms or dropping ownership assertions would hide
  incorrect placement. The available panic alone does not establish the correct
  resolution of nested occurrence identities.
- FreeCAD/Inventor decoded history failures require distinguishing upstream decode
  regressions from projection gaps. The helix panic explicitly reports an upstream
  evaluation of a tool body for an operation that builds none. That decode cannot
  be repaired by changing Dutchman fixtures or expectations at this fixed pin.
- Production body, blend, hole and sheet operand projectors still assume removed
  body/face/edge PickTarget variants in some paths. Typed fixture translation fixes
  deserialization, but migrating those readers requires preserving input-state and
  occurrence provenance; accepting final resolved IDs indiscriminately is unsafe.
- CLI narrowing, MCP and preflight failures depend on usable decoded feature history;
  their assertions must remain until that history is restored. Golden macro/sketch
  differences likewise need semantic validation before any expectation update.
- No expectations or golden files were updated. No test was skipped or ignored.

## Checks

- Direct rustfmt on changed Rust files: passed (via absolute installed tool path).
- `git diff --check`: passed.
- `python3 scripts/changelog.py check`: passed.
- Cargo tests and clippy: not run; prohibited by this brief. GitHub CI still needed.

## Failure-by-failure ledger

Every distinct failing binary/test pair from the supplied CI log follows. “Fix”
means the observed failure has a shared change above, pending CI; “Unresolved”
means no validated repair is claimed. Locations and observed symptoms are retained
so unresolved work does not disappear behind the large serialization group.

- `dutchman-core assembly::tests::a_design_inserted_into_this_one_is_placed_and_joined_as_a_whole` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:8898:9:`: ["joint 1: it joins a component of another design"]

- `dutchman-core assembly::tests::a_folded_fusion_root_keeps_the_history_no_component_owns` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6096:65:`: called `Option::unwrap()` on a `None` value

- `dutchman-core assembly::tests::a_frame_named_through_its_container_is_moved_into_the_part_it_is_on` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-core assembly::tests::a_grounded_nested_occurrence_keeps_its_world_placement` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:8648:9:`: [[1.0, 0.0, 0.0, 30.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]

- `dutchman-core assembly::tests::a_joint_picking_an_inserted_containers_child_keeps_its_source_world_pose` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:7155:17:`: [0]: [[1.0, 0.0, 0.0, 200.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] != [[1.0, 0.0, 0.0, 100.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]

- `dutchman-core assembly::tests::a_native_selection_of_the_same_sketch_does_not_stop_the_instance_check` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6306:50:`: called `Option::unwrap()` on a `None` value

- `dutchman-core assembly::tests::a_nested_occurrence_named_by_its_key_alone_is_found_inside_its_container` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6233:9:`: assertion failed: feature_ids(&part).contains(&"synthetic:model:feature#sketch".to_owned())

- `dutchman-core assembly::tests::a_repeated_component_carries_a_sketch_at_the_only_fitting_instance` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6233:9:`: assertion failed: feature_ids(&part).contains(&"synthetic:model:feature#sketch".to_owned())

- `dutchman-core assembly::tests::a_repeated_component_checks_every_curve_for_a_whole_sketch_selection` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6288:14:`: called `Option::unwrap()` on a `None` value

- `dutchman-core assembly::tests::a_repeated_component_uses_region_boundaries_to_place_a_sketch` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6275:13:`: assertion failed: feature_ids(&part).contains(&"synthetic:model:feature#sketch".to_owned())

- `dutchman-core assembly::tests::an_outer_joint_places_an_unposed_holder_with_its_internal_joint` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6166:14:`: called `Option::unwrap()` on a `None` value

- `dutchman-core assembly::tests::each_components_own_history_comes_with_the_component` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-core assembly::tests::fixed_joints_join_the_placements_they_name` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:8483:25:`: {"distance":7.0,"kind":"slider","translation_offset":[4.0,6.0,8.0]}, opposed: [[0.9950041652780257, -0.09983341664682813, 0.0, 114.79912986448609], [-0.09983341664682813, -0.9950041652780257, 0.0, 26.639779855311158], [0.0, 0.0, -1.0, 40.0]]

- `dutchman-core assembly::tests::historical_face_metadata_carries_the_sketch_and_preserves_the_face_fallback` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6166:14:`: called `Option::unwrap()` on a `None` value

- `dutchman-core assembly::tests::joint_offsets_close_on_the_second_connector_for_each_frame_sense` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:8483:25:`: {"distance":7.0,"kind":"slider","translation_offset":[4.0,6.0,8.0]}, opposed: [[0.9950041652780257, -0.09983341664682813, 0.0, 114.79912986448609], [-0.09983341664682813, -0.9950041652780257, 0.0, 26.639779855311158], [0.0, 0.0, -1.0, 40.0]]

- `dutchman-core assembly::tests::joints_solve_in_timeline_order_not_id_order` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-core assembly::tests::revolute_limits_are_kept_and_a_one_sided_one_is_left_out` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-core/src/assembly.rs:6850:32:`: index out of bounds: the len is 0 but the index is 0

- `dutchman-core decode::tests::alibre_history_rows_drop_the_history_note` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-core/src/decode.rs:1972:14:`: called `Result::unwrap()` on an `Err` value: Error("unknown field `kind`, expected one of `operation`, `assembly`, `refine`, `fuzzy_tolerance`", line: 0, column: 0)

- `dutchman-freecad tests::cadir_joint_families_and_independent_bounds_are_mapped` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-freecad/src/tests.rs:378:5:`: Flattened("history stopped at feature \"Profile\": part imported as STEP: feature \"Solid\": native is not mapped yet; parts kept as embedded STEP geometry")

- `dutchman-freecad tests::common::legacy::body::tests::body_fixtures_use_typed_design_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy_body.rs:160:53:`: called `Result::unwrap()` on an `Err` value: Error("target: unknown variant `body`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-freecad tests::common::legacy::dress_up::tests::dress_up_rows_deserialize_as_current_cadmpeg_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-freecad tests::common::legacy::preservation_tests::geometry_edits_preserve_the_original_design_records` — Fix: complete the replacement design fixture in legacy.rs. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy.rs:1124:59:`: called `Result::unwrap()` on an `Err` value: "missing field `sketches` at line 1 column 758"

- `dutchman-freecad tests::common::legacy::sweeps::tests::sweep_and_loft_payloads_use_the_locked_design_types` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-freecad tests::freecad_refusals_stop_the_prefix_and_keep_later_sketches` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-freecad tests::import_only_and_unmapped_features_keep_step_and_report_each_feature` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-freecad/src/tests.rs:378:5:`: Flattened("history stopped at feature \"Profile\": part imported as STEP: feature \"Solid\": native is not mapped yet; parts kept as embedded STEP geometry")

- `dutchman-freecad tests::joint_attachment_offsets_grounding_and_operand_refusals_are_explicit` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde_json-1.0.157/src/value/index.rs:78:18:`: cannot access index 0 of JSON null

- `dutchman-freecad tests::joints_core_left_out_are_reported_only_when_the_macro_cannot_build_them` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-freecad/src/tests.rs:636:60:`: called `Result::unwrap()` on an `Err` value: "unknown variant `rack_pinion`, expected one of `rigid`, `revolute`, `slider`, `cylindrical`, `planar`, `ball`, `pin_slot`, `native` at line 1 column 1638"

- `dutchman-freecad tests::partial_history_keeps_pad_and_sketch_beside_the_final_step` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-freecad tests::partial_prefix_uses_timeline_order_and_excludes_suppressed_features` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-freecad tests::shared_mapping_failure_keeps_later_sketches_but_no_later_solids` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-freecad tests::sketch_constraints_keep_their_evaluated_dimensions` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-freecad/src/tests.rs:444:5:`: assertion failed: script.contains("parameter_table(json.loads(")

- `dutchman-freecad tests::synthetic_histories_match_macro_goldens` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/src/../tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-freecad tests::unsupported_joint_families_and_fixed_limits_have_specific_notes` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-freecad/src/tests.rs:636:60:`: called `Result::unwrap()` on an `Err` value: "unknown variant `rack_pinion`, expected one of `rigid`, `revolute`, `slider`, `cylindrical`, `planar`, `ball`, `pin_slot`, `native` at line 1 column 1638"

- `dutchman-solidcraft history::sketch::tests::a_decoded_fusion_sketch_matches_its_golden_copy` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-solidcraft testing::design::legacy::body::tests::body_fixtures_use_typed_design_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/src/../tests/common/legacy_body.rs:160:53:`: called `Result::unwrap()` on an `Err` value: Error("target: unknown variant `body`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft testing::design::legacy::dress_up::tests::dress_up_rows_deserialize_as_current_cadmpeg_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/src/../tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft testing::design::legacy::preservation_tests::geometry_edits_preserve_the_original_design_records` — Fix: complete the replacement design fixture in legacy.rs. Observed at `crates/dutchman-solidcraft/src/../tests/common/legacy.rs:1124:59:`: called `Result::unwrap()` on an `Err` value: "missing field `sketches` at line 1 column 758"

- `dutchman-solidcraft testing::design::legacy::sweeps::tests::sweep_and_loft_payloads_use_the_locked_design_types` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidcraft/src/../tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-solidcraft::assembly a_sketch_a_component_owns_is_written_once_under_it_and_the_rest_stay_at_the_root` — Unresolved: Nested placement/ownership semantics require an independent production repair; no justified expectation change established. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:985:5:`: [("Layout 1", Number(0)), ("Layout 3", Number(0))]

- `dutchman-solidcraft::assembly a_sketch_of_a_component_without_bodies_sits_under_that_component` — Fix: order design scopes by definition in ir_wire.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:1028:57:`: called `Result::unwrap()` on an `Err` value: "`design.scopes` states its records out of id order or states an id twice"

- `dutchman-solidcraft::assembly an_assembly_parts_unverified_history_can_be_kept_hidden_beside_its_original` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:285:59:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 13929"

- `dutchman-solidcraft::assembly an_assemblys_own_sketches_are_kept_hidden_in_the_design` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-solidcraft::assembly an_unwritable_sibling_keeps_the_written_bodys_appearance` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2207:60:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 16039"

- `dutchman-solidcraft::assembly common::legacy::body::tests::body_fixtures_use_typed_design_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/tests/common/legacy_body.rs:160:53:`: called `Result::unwrap()` on an `Err` value: Error("target: unknown variant `body`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft::assembly common::legacy::dress_up::tests::dress_up_rows_deserialize_as_current_cadmpeg_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft::assembly common::legacy::preservation_tests::geometry_edits_preserve_the_original_design_records` — Fix: complete the replacement design fixture in legacy.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy.rs:1124:59:`: called `Result::unwrap()` on an `Err` value: "missing field `sketches` at line 1 column 758"

- `dutchman-solidcraft::assembly common::legacy::sweeps::tests::sweep_and_loft_payloads_use_the_locked_design_types` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-solidcraft::assembly component_appearance_bindings_colour_imports_and_stored_solids` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2207:60:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 16039"

- `dutchman-solidcraft::assembly each_parts_history_is_reported` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:217:59:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 13929"

- `dutchman-solidcraft::assembly folders_keep_mapped_history_and_its_suppressed_original` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:255:59:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 13929"

- `dutchman-solidcraft::assembly joint_offsets_keep_the_written_snaps_closed` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2207:60:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 16039"

- `dutchman-solidcraft::assembly parallel_parts_keep_the_complete_container_and_report_in_serial_order` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2107:59:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 13935"

- `dutchman-solidcraft::assembly reflection_flattens_only_the_mirrored_definitions_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2207:60:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 16039"

- `dutchman-solidcraft::assembly saved_wire_edges_keep_the_solid_appearance_in_each_placement` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2207:60:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 16039"

- `dutchman-solidcraft::assembly saved_wire_edges_keep_the_solid_bodys_original_name` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/assembly.rs:2207:60:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 16039"

- `dutchman-solidcraft::helpers a_point_used_by_a_resolved_coordinate_system_keeps_history` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/helpers.rs:204:5:`: assertion failed: !matches!(outcome.check, Check::Flattened(_))

- `dutchman-solidcraft::helpers shape_binder_source_plane_is_carried_in_the_attached_sketch` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/helpers.rs:127:5:`: assertion failed: mapping.features.is_ok()

- `dutchman-solidcraft::helpers unused_coordinate_system_does_not_flatten_a_pad` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/helpers.rs:38:10:`: called `Option::unwrap()` on a `None` value

- `dutchman-solidcraft::helpers used_point_reports_the_missing_dependent_placement` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::helpers used_subshape_binder_reports_missing_source_geometry` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/helpers.rs:85:10:`: called `Option::unwrap()` on a `None` value

- `dutchman-solidcraft::history a_base_feature_holding_every_body_writes_no_second_copy` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_base_feature_imports_its_own_body_when_the_source_keeps_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_base_feature_is_imported_where_it_stands_in_the_timeline` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_base_feature_proven_to_hold_no_bodies_builds_nothing` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_base_flange_becomes_a_solidcraft_sheet_under_a_rule_of_its_thickness` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_blocker_keeps_the_prefix_and_later_resolved_sketches` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_split_by_a_datum_plane_keeps_each_piece_named` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_split_by_a_flat_face_splits_along_its_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_split_by_adjacent_coplanar_faces_splits_along_their_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_split_uses_the_signed_offset_datum_frame` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_the_source_hides_stays_hidden_when_the_history_rebuilds_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_body_the_source_leaves_unnamed_gets_a_name_later_features_can_target` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_boolean_referencing_a_removed_tool_reports_a_history_blocker` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_chord_length_fillet_maps_to_solidcraft_s_chord_style` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_circle_keeps_its_closed_periodic_spline_hole` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_clamped_nonperiodic_closed_spline_also_bounds_a_hole` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_complete_replay_difference_checks_checkpoints_before_discarding_the_prefix` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_consumed_body_without_a_producer_reuses_the_body_it_is_a_state_of` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_corner_that_leaves_its_body_unchanged_needs_no_feature` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:22361:5:`: 2 of 2 features rebuilt; unverified: verification turned off

- `dutchman-solidcraft::history a_curve_another_feature_names_stays_real_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_cut_before_any_feature_builds_a_body_is_refused_when_mapping` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_design_cadmpeg_decodes_no_feature_of_is_a_stop_not_a_design_without_history` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:11462:57:`: called `Result::unwrap()` on an `Err` value: "not of the form codec:name at line 1 column 408"

- `dutchman-solidcraft::history a_design_extent_the_design_leaves_unstated_is_refused_not_guessed` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-solidcraft::history a_design_of_parameters_alone_is_written_with_its_parameters` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_design_only_extrude_maps_like_the_same_extrude_stated_as_model_rows` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_directed_oblique_hole_on_a_historical_cylinder_keeps_its_axis` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_distance_angle_chamfer_requires_perpendicular_input_faces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_drilled_form_keeps_its_included_angle_and_shoulder_depth` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_face_at_an_angle_to_the_sketch_is_gated_to_solidcraft_0_44` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_face_colour_becomes_a_face_look_on_that_face` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_face_end_does_not_silently_reverse_the_extrude` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_face_extrude_reapplied_to_a_base_body_stored_as_the_design_ends_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_face_moved_along_its_normal_becomes_an_offset_face_at_a_point_inside_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_feature_pattern_names_its_seed` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_fillet_of_tangency_weight_one_maps_as_a_circular_fillet` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_fillet_remains_mapped_when_standing_up` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_fixed_plane_draft_pulls_along_its_neutral_faces_outward_normal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_flipped_draft_pulls_against_its_neutral_face_and_writes_the_angles_size` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_fusion_sketch_on_an_offset_construction_plane_starts_at_the_projected_model_origin` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_helix_surface_is_written_to_the_step_and_needs_no_note` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_historical_face_extrude_without_a_replay_waits_for_one` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_historical_face_is_deleted_by_a_point_inside_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_historical_face_without_edge_geometry_is_refused_for_that_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_can_select_sketch_points_or_circle_centres` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_on_a_face_the_box_primitive_lacks_still_refuses` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_on_a_historical_plane_is_proven_against_the_cap_it_drills_into` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_on_a_historical_plane_the_cube_never_had_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_on_the_face_of_a_box_primitive_maps` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_that_is_not_along_a_radius_of_its_historical_cylinder_says_so` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_to_an_earlier_cap_keeps_a_point_on_that_face` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_touching_its_square_from_inside_is_named_by_a_point_between_them` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_hole_touching_its_square_keeps_the_refusal_before_solidcraft_054` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_host_evaluator_proves_a_blend_and_verifies_the_fixture` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_host_evaluator_reports_geometry_warnings_after_replacing_a_differing_replay` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_host_evaluator_skips_parameter_verification_for_history_without_parameters` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_join_before_any_body_makes_and_names_the_first_body` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_join_that_loses_a_body_keeps_its_untargeted_mapping` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_join_that_merges_no_body_targets_its_output_body` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_later_face_end_can_select_the_first_half_of_a_split_extrude` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_later_unresolved_sketch_is_reported_without_losing_the_prefix` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_list_of_profile_loops_leaves_unused_curves_construction` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_along_a_guide_rail_keeps_its_rail` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_between_sketch_profiles_becomes_a_solidcraft_loft` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_inside_an_assembly_keeps_its_own_sketches` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_rail_of_edges_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_section_of_several_faces_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_section_taking_several_loops_of_its_sketch_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loft_section_that_is_a_historical_face_waits_for_the_replay_that_proves_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loop_around_another_loop_the_selection_names_is_a_ring_and_a_disc` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loop_no_feature_takes_is_written_as_construction` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_loose_corner_is_held_so_a_parameter_edit_moves_only_what_it_drives` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_measured_difference_keeps_the_source_base_before_the_failed_edit` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_mirror_of_a_draft_is_refused_by_name` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_mirror_of_features_becomes_a_solidcraft_mirror` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_missing_recipe_imports_its_stored_result_and_a_later_fillet_maps` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_missing_recipe_uses_final_geometry_only_without_later_body_changes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_native_face_deletion_is_refused_for_its_selection` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_native_feature_named_as_built_still_stops_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_native_pick_of_the_one_region_gets_the_sketch_copy_without_its_dividers` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_native_symmetric_extrude_keeps_its_literal_distance` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_negative_second_extent_adds_to_a_start_offset` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_negative_second_extent_spans_the_slab_between_both_ends` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_new_body_extrude_to_a_historical_curved_face_imports_its_result_and_later_features_continue` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_nonplanar_attachment_keeps_reference_curves_and_independent_features` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_nonzero_evaluator_exit_without_named_failures_writes_an_unverified_design` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_one_sided_partial_revolve_of_a_face_across_its_axis_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_one_sided_revolve_with_profiles_on_both_sides_names_the_missing_proof` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_assembly_part_keeps_its_features_then_removes_their_bodies_and_imports_the_rest` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_assembly_part_without_named_bodies_keeps_the_hidden_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_component_is_hidden_in_every_assembly_placement` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_component_is_hidden_through_repeated_subassemblies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_history_for_a_solidcraft_without_the_remove_feature_keeps_the_hidden_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_part_keeps_its_features_then_removes_their_bodies_and_imports_the_rest` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_part_without_named_bodies_keeps_the_hidden_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_partial_revolve_angle_follows_the_parameter_that_sets_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_plain_drilled_form_keeps_its_angle_and_shoulder_depth` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_plain_drilled_to_face_hole_keeps_its_shoulder_depth` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_plate_attached_along_two_edges_is_one_flange_on_both` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_plate_starting_at_the_outer_face_is_the_same_edge_flange` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_prefix_inside_the_source_shape_is_not_kept_when_only_a_blend_follows` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_prefix_that_holds_the_source_shape_stays_when_only_a_blend_follows` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_profile_region_is_inferred_when_only_one_candidate_measures_as_the_source` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_radial_hole_on_a_historical_cylinder_starts_where_its_placement_says` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_refused_curved_end_imports_its_stored_new_body_and_later_features_continue` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_refused_source_import_reports_missing_geometry_as_a_last_resort` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_region_whose_holes_cross_is_named_by_a_point` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_replay_that_runs_out_of_time_refuses_the_blend` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_resolved_selection_of_a_captured_base_body_is_not_ambiguous` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_retained_prefix_with_a_measured_source_state_difference_uses_the_final_import` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_revolve_about_a_line_of_its_sketch_keeps_that_line` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_revolve_of_a_historical_face_waits_for_the_replay_that_proves_the_face` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_selected_crossed_loop_maps_to_its_atomic_regions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_self_intersection_between_endpoints_splits_the_profile` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_simple_hole_at_a_sketch_circle_becomes_a_solidcraft_hole` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_single_curve_whole_sketch_maps_as_a_sweep_path` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sketch_and_extrude_history_is_written` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sketch_on_the_end_of_a_feature_moves_with_the_dimensions_that_place_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sketch_with_no_timeline_row_is_written_before_the_extrude_that_uses_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sketchless_extrude_whose_body_a_later_fillet_changes_says_why_it_stops` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_spatial_sketch_becomes_a_3d_sketch_and_a_sweep_follows_its_curves` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_checkpoint_is_not_taken_at_the_import_helper_before_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_face_that_cannot_be_mapped_is_left_out_and_the_history_continues` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_of_a_base_features_body_does_not_import_it_twice` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_of_a_body_that_exists_only_earlier_imports_it_first` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_places_a_body_moved_by_its_own_transform_before_naming_the_pieces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_reuses_a_base_import_selected_by_the_final_body_identity` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_with_a_native_target_splits_the_body_it_consumed` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_split_with_several_consumed_history_bodies_is_refused_by_name` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_stepped_shape_target_keeps_a_named_stop` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_stored_result_reports_an_external_profile_only_for_the_affected_feature` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sweep_along_a_curve_a_spatial_sketch_could_not_carry_stops_the_history_there` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sweep_along_sketch_curves_becomes_a_solidcraft_sweep` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sweep_along_the_3d_curves_of_an_unresolved_sketch_still_maps` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sweep_guide_rail_keeps_its_sketch_and_curve_selection` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sweep_inside_an_assembly_keeps_its_own_sketches` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_sweep_selecting_spatial_curves_by_native_records_is_a_precise_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_symmetric_through_all_extent_is_mapped` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_through_all_hole_proves_a_whole_region_extrusion_cap` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_tilted_coil_profile_is_moved_with_a_note_and_an_axial_one_is_untouched` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_two_sided_extrude_can_end_at_a_face_along_the_positive_normal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_unified_thread_is_gated_by_target_through_a_conversion` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history a_whole_sketch_loft_rail_is_its_one_curve` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history additional_sketch_relations_keep_their_intent_and_cube_volume` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_annulus_disc_and_remote_region_cannot_claim_uniqueness_from_shared_centroids` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_attached_plate_and_its_bend_become_one_edge_flange` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_attached_plate_that_is_not_a_plain_edge_flange_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_empty_base_region_does_not_consume_an_import_name` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_extrude_distance_follows_the_parameter_that_sets_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_extrude_distance_keeps_its_value_when_no_single_parameter_matches` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_extrude_whose_region_differs_from_the_source_end_cap_is_blocked` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_extrude_whose_region_matches_the_source_end_cap_is_kept_and_proven` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_extrude_with_no_end_cap_in_the_model_is_kept_but_its_profile_is_unproven` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_incomplete_alternative_cannot_make_a_matching_region_look_unique` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inferred_native_profile_is_kept_only_when_the_body_check_confirms_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inferred_native_profile_is_refused_without_a_matching_body_check` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inferred_partial_profile_needs_known_bodies_at_its_own_source_state` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inventor_angle_dimension_drives_its_angle_parameter` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inventor_axis_distance_dimension_drives_half_its_parameter` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inventor_extrude_distance_keeps_its_expression_and_follows_the_user_parameter` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inventor_extrude_distance_keeps_its_value_when_the_bound_parameter_differs` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_inventor_part_keeps_its_parameter_expressions` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:20756:28:`: d1: 25mm

- `dutchman-solidcraft::history an_inventor_parts_hole_center_alignments_are_carried` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:20521:5:`: ["11 of 18 constraints not carried (native design relation: its native operands have no resolved neutral relation ×11 [#1, #2, #3, #4, #5, #6, #7, #8 and 3 more]); its geometry is exact"]

- `dutchman-solidcraft::history an_inventor_shaped_extrude_needs_confirmation_for_several_profiles` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_offset_datum_with_independent_sketch_consumers_does_not_stop_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_omitted_base_region_does_not_discard_history_or_shift_body_colours` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_open_selected_curve_candidate_can_fall_back_to_a_confirmed_carrier` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_opening_check_that_runs_out_of_time_leaves_the_design_unverified` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_ordinary_loft_refusal_keeps_its_reason_with_a_stored_result` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_unresolved_sketch_is_a_named_loss_and_the_extrude_using_its_curves_still_maps` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_unresolved_sketch_keeps_an_unused_3d_sketch_as_reference_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_unused_joint_origin_does_not_stop_later_body_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history an_unverified_history_can_be_kept_hidden_beside_the_visible_original` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history analytic_terminal_bands_keep_exact_carriers_trims_and_target_gates` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history arc_angle_chamfers_keep_older_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history as_built_joints_between_features_do_not_stop_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history assembly_cleanup_uses_automatic_names_from_the_renamed_prefix` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history attached_plates_accept_explicit_single_base_profile_selections` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history attached_plates_name_base_profiles_that_cannot_be_proven` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history attached_plates_name_curved_base_profiles_and_thickness_edge_picks` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history attached_plates_refuse_unproven_nonrectangular_base_picks` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history attached_plates_use_the_actual_concave_base_edge_on_either_face_and_winding` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history before_0_44_a_sweep_along_an_unresolved_sketch_keeps_the_original_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_keep_multiple_picks_and_groups_and_refuse_repeated_geometry_and_weights` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_on_a_full_circle_need_the_circle_its_faces_and_the_source_cut` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_refuse_missing_foreign_or_ambiguous_input_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_refuse_unsupported_dimensions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_refuse_unsupported_dimensions_and_unordered_reference_faces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_select_symmetric_edges_by_their_own_input_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history blends_without_a_solidcraft_to_replay_the_history_are_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history body_mirrors_select_named_bodies_and_keep_the_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history body_moves_keep_resolved_transforms_and_selected_bodies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history body_moves_rebuild_from_a_captured_base_with_two_identity_aliases` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history body_moves_refuse_copies_unresolved_bodies_and_older_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history body_patterns_resolve_generated_and_input_state_seeds` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history body_patterns_use_names_assigned_by_earlier_features` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history booleans_map_target_tools_operation_and_retention` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history bounded_conics_and_weighted_beziers_preserve_their_shape` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history bounded_entry_recess_points_follow_the_existing_version_gate` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history boxes_along_the_model_axes_become_solidcraft_boxes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history cancelling_two_sided_extents_are_refused_with_a_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history candidates_that_measure_alike_are_a_tie_unless_one_alone_has_the_source_faces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history cc0_freecad_mirror_and_full_turn_match_recipe_volumes` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:7761:9:`: S13c.FCStd:

- `dutchman-solidcraft::history cc0_freecad_subshape_binder_keeps_the_earlier_pad` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history cc0_spreadsheet_formulas_keep_their_decoded_parameter_dependencies` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-solidcraft::history checkpoint_backoff_keeps_three_edits_before_the_fourth_difference` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history checkpoint_backoff_still_rejects_a_prefix_inside_the_final_shape` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history checkpoint_backoff_stops_at_an_unmeasured_checkpoint_but_allows_an_extra_body` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history circles_points_and_unmappable_geometry_in_a_spatial_sketch_are_reported` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history circular_extent_faces_preserve_geometry_on_older_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history circular_extent_faces_use_the_earlier_bodys_placement` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history classified_circular_extent_faces_use_the_outer_trim` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history clockwise_rounded_corners_and_slot_arcs_keep_source_sweeps_and_midpoints` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history closed_blends_distinguish_missing_historical_carriers_from_non_circular_curves` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `supplied CI log`: No matching panic block; requires CI reproduction before changing behavior.

- `dutchman-solidcraft::history closed_circle_blends_keep_older_targets_and_non_circular_curves_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history closed_circle_blends_refuse_ellipses_whose_samples_alias_a_circle` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history coils_become_solidcraft_coils` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history coils_map_signed_extents_and_reverse_the_axis_and_turning_flag_together` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history coils_solidcraft_cannot_build_flatten_the_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history common::legacy::body::tests::body_fixtures_use_typed_design_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/tests/common/legacy_body.rs:160:53:`: called `Result::unwrap()` on an `Err` value: Error("target: unknown variant `body`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft::history common::legacy::dress_up::tests::dress_up_rows_deserialize_as_current_cadmpeg_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft::history common::legacy::preservation_tests::geometry_edits_preserve_the_original_design_records` — Fix: complete the replacement design fixture in legacy.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy.rs:1124:59:`: called `Result::unwrap()` on an `Err` value: "missing field `sketches` at line 1 column 758"

- `dutchman-solidcraft::history common::legacy::sweeps::tests::sweep_and_loft_payloads_use_the_locked_design_types` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-solidcraft::history compatibility_floor_blocks_composite_chains_but_keeps_single_stages` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history complete_spatial_hole_arrays_get_an_editable_location_sketch` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history composite_mirrors_chain_multiple_reflections_and_circular_copies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history composite_mirrors_multiply_the_previous_instance_set_in_order` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history conical_helical_sweeps_name_the_missing_solidcraft_option` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history contour_flanges_keep_arc_entities_in_source_order` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history contour_flanges_keep_the_open_section_bend_rule_and_signed_travel` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history contour_flanges_report_unexpressible_sections_and_keep_the_source_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history coplanar_construction_datums_preserve_reversed_extrude_placement` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history copying_body_moves_keep_the_source_and_name_the_copy` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history cosmetic_hole_threads_keep_the_designation_and_resolved_bore` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history counterbores_and_countersinks_keep_their_entry_dimensions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history countersink_to_face_with_a_drill_point_keeps_later_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history curved_end_joins_unrelated_refusals_and_missing_results_still_stop` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history curved_hole_entries_keep_older_targets_open_with_a_named_blocker` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history curved_hole_entries_require_replay_even_when_the_plane_is_known` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history curved_hole_placements_outside_the_face_or_inside_its_existing_hole_are_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history curves_bounding_no_profile_a_feature_uses_are_written_as_construction` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history cylindrical_drafts_select_the_wall_and_write_both_taper_directions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history directed_trimmed_revolves_select_the_interior_of_each_half_disc` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history drafted_same_side_spans_keep_their_refusal_on_052` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history drafts_below_the_release_window_keep_the_original_geometry_with_a_named_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history drafts_require_selected_faces_on_the_target_body` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history drafts_that_are_not_mapped_yet_are_refused_by_name` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history each_sketch_sits_under_the_part_that_owns_it_and_a_consumed_one_stays_shown` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history edge_flanges_pick_their_own_input_edges_and_keep_dimensions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history edge_flanges_refuse_bases_without_a_proven_rectangular_body` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history edge_flanges_refuse_final_body_edge_selections` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history edge_flanges_refuse_unproven_picks_and_unexpressible_options` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history empty_sketch_placeholders_explain_the_missing_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history entry_recesses_write_flat_tips_only_for_new_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history equal_two_sided_revolves_become_symmetric` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history equal_weight_rational_splines_are_polynomial_control_splines` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history every_measured_replay_difference_removes_the_edited_body_and_reports_the_amount` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history every_non_angle_revolve_end_has_a_specific_refusal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history explicit_regions_keep_unused_layout_lines_out_of_their_holes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history extrude_output_consumed_by_a_later_join_keeps_its_history_binding_and_replays` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history face_extrudes_start_on_their_own_proven_profile_face` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history face_selections_that_cannot_be_placed_stop_the_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history failed_rebuilds_keep_the_final_shape_and_name_the_feature_even_without_source_measurements` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history fallback_links_only_the_saved_reference_sketch` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history feature_profiles_do_not_treat_reference_axes_as_profile_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history feature_profiles_keep_original_geometry_for_targets_before_045` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history feature_profiles_require_an_earlier_active_resolved_planar_sketch` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history feature_profiles_still_compare_the_selected_area_with_the_source_cap` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history feature_profiles_take_the_complete_bound_sketch_for_extrudes_and_revolves` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history fixed_curves_hold_the_radius_and_ellipse_radius_dimensions_use_the_minor_radius` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history flattened_history_keeps_mapped_sketches_hidden_in_source_order` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history flattened_history_leaves_out_a_sketch_that_does_not_map` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history flattened_history_leaves_out_a_sketch_with_an_unresolved_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history freecad_cc0_negative_distance_replays_without_flattening` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:18072:10:`: called `Option::unwrap()` on a `None` value

- `dutchman-solidcraft::history freecad_f13a_keeps_its_helix_and_replays_at_the_recipe_volume` — Unresolved: Upstream decoded evaluation contradicts its operation at the fixed pin; requires a cadmpeg repair. Observed at `crates/dutchman-solidcraft/tests/history.rs:3059:6:`: called `Result::unwrap()` on an `Err` value: Checks { message: "cadmpeg's model of it fails its checks (1 errors): evaluation evaluates the tool body of fcstd:design:feature#AdditiveHelix, whose operation in the evaluation's configuration builds none; a geometry-only retry was not needed: the failing checks do not involve history, sketches or parameters", facts: CheckFacts { findings: {"design": 1}, curve_kinds: {}, retry: false } }

- `dutchman-solidcraft::history freecad_periodic_spline_recipes_keep_their_history` — Unresolved: Requires independent decode/projection investigation and semantic validation; the supplied panic does not justify changing the expected behavior. Observed at `crates/dutchman-solidcraft/tests/history.rs:8197:9:`: N04a.FCStd: N04a.FCStd: flattened: feature "Sketch": native is not mapped yet

- `dutchman-solidcraft::history full_and_symmetric_revolves_are_written` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history full_turn_endpoints_keep_only_distinct_instances` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history generated_combine_tools_require_a_single_declared_producer_result` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history generated_loft_apex_names_do_not_shadow_source_features` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history guide_rails_cannot_be_combined_with_sweep_options` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history helical_sweeps_block_history_for_the_compatibility_floor` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history helical_sweeps_keep_the_profile_axis_law_hand_and_operation` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history helper_info_survives_mapping_and_replay_fallbacks` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history hems_explain_the_form_or_dimension_that_cannot_be_expressed` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history historical_curved_end_requires_bounded_states_and_unique_face_membership` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history hole_thread_details_solidcraft_lacks_are_reported_not_blocking` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history holes_refuse_unproven_faces_and_unsupported_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history import_only_never_writes_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history imported_thread_without_input_keeps_the_unproven_note` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history inspecting_an_assembly_maps_each_parts_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history intermediate_coincident_join_does_not_confirm_scope_from_centres` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history inventor_native_record_classes_explain_the_stop_without_guessing_sheet_metal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history later_body_mirrors_require_boolean_tools_to_be_retained` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history later_patterns_can_select_a_whole_composite_mirror_result` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history listed_concentric_profiles_with_a_thin_gap_are_one_annulus` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history loft_sections_in_one_sketch_keep_their_selected_regions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history loft_settings_audit_preserves_source_order_and_two_section_mode` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history lofts_solidcraft_would_build_differently_flatten_the_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history loops_that_share_part_of_an_edge_are_named_by_points` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history major_elliptical_arcs_are_exact_conic_chains_in_a_whole_sketch` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history measured_inference_precedes_an_eligible_stored_result` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history measured_regions_are_not_tried_without_a_solidcraft_check` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history measured_regions_require_complete_surface_comparisons_when_checking_the_final_shape` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history measured_regions_require_every_body_measurement_on_both_sides` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history missing_recipes_without_a_stored_result_and_cuts_still_stop` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history modeled_thread_retains_final_geometry_and_reports_the_missing_recipe` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history multi_side_tapers_require_052_and_preserve_travel` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history multibody_blends_keep_unsupported_dimensions_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history native_loft_profiles_name_the_missing_section_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history native_parameters_do_not_change_a_fallback_without_mapped_sketches` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history native_selections_resolve_one_even_odd_region` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history native_threads_and_exit_treatments_are_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history new_split_paths_flatten_with_a_named_reason_below_the_release_window` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history nonplanar_extent_starts_keep_a_named_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history nonuniform_spline_constraints_follow_chain_endpoints_and_fixed_pieces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history nonuniform_spline_profiles_keep_one_closed_loop_and_extrude` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history nonuniform_spline_projected_copies_keep_every_control_point` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history nonuniform_spline_sweep_paths_expand_the_source_curve` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history offset_face_body_binding_preserves_older_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history offset_faces_count_live_bodies_instead_of_source_aliases` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history offset_faces_move_on_the_one_body_that_owns_them_in_a_several_body_input` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history offset_faces_refuse_faces_of_several_bodies_or_without_an_owner` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history offset_faces_refuse_input_topology_without_unique_body_ownership` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history one_sided_extrude_draft_keeps_its_sign_in_both_directions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history one_sided_revolves_bound_circular_profiles` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history one_sided_revolves_follow_the_oriented_axis` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history one_sided_revolves_keep_selected_curves_and_a_sketch_axis` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history opaque_generated_edge_identities_are_supported_cadir_but_need_source_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history opening_the_spline_does_not_infer_a_hole` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history output_links_name_saved_features_and_inspection_writes_nothing` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history overlapping_crossing_curves_keep_the_refusal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history parallel_plane_ended_extrudes_use_free_to_object_points` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_assembly_history_keeps_reference_sketches_without_a_body_prefix` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_circular_patterns_include_both_ends` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_entry_recesses_keep_the_target_in_parts_and_assemblies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_helices_keep_the_target_in_parts_and_assemblies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_history_appearance_bindings_reach_the_visible_original` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_history_is_independent_of_the_native_source_format` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_history_is_not_required_to_keep_sketches_without_timeline_rows` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history partial_history_keeps_a_sketch_without_a_timeline_row` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history parts_inside_an_assembly_keep_their_own_body_and_face_colours` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history parts_keep_their_histories_inside_an_assembly` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history pasted_copies_are_imported_where_the_paste_stands_in_the_timeline` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history path_patterns_use_mapped_sketch_curves_and_arc_length_spacing` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history pattern_refusals_identify_the_unrepresentable_option` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history patterns_refuse_unnamed_bodies_and_excessive_rectangular_products` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history periodic_spline_profiles_keep_editable_history_and_profile_selections` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history placed_cylinders_and_cones_become_solidcraft_primitives` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history planar_circular_and_mixed_boundaries_supply_extent_picks` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_ended_extrudes_after_bodies_end_at_a_blind_distance` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_ended_extrudes_after_bodies_end_on_a_face_surface` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_ended_extrudes_after_bodies_name_the_release_for_older_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_ended_extrudes_after_bodies_refuse_a_plane_behind_the_start` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_ended_extrudes_follow_a_placed_sketch_normal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_ended_extrudes_keep_start_offsets_and_two_sided_travel` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history plane_started_extrudes_start_at_the_plane_offset` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history pointed_to_face_holes_still_require_a_proven_earlier_cap` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history positive_two_sided_extents_keep_their_distance2` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history primitives_solidcraft_cannot_place_flatten_the_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history projection_leaves_a_document_with_model_history_alone` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history proved_consumed_boolean_tools_keep_names_only_on_044` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history reference_sketches_preserve_duplicate_source_names` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history regular_explicit_pattern_locations_map_to_spacing_and_span` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history resolved_curved_ends_use_interior_surface_picks_and_keep_the_version_gate` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history resolved_face_ends_and_starts_use_solidcraft_picks` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history resolved_loft_point_ends_become_sketch_points` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history reverse_start_offsets_and_two_sided_distances_follow_the_normal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history revolve_axis_requires_source_resolution_even_with_a_straight_profile_edge` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history revolve_axis_sources_use_the_resolved_line_placement` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history revolve_construction_options_map_or_name_the_face_maker` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history rotated_and_slid_faces_are_refused_for_their_motion` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history ruled_and_surface_lofts_map_to_what_solidcraft_builds` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history scoped_extrudes_keep_older_target_bytes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history scoped_extrudes_keep_the_previous_mapping_without_source_proof` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history selected_regions_resolve_their_shared_circle_before_choosing_points` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history selecting_nested_loops_leaves_the_inner_one_a_hole` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history shape_ended_extrudes_name_unresolved_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history shape_ended_extrudes_refuse_multiple_target_faces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history shape_ended_extrudes_use_the_resolved_planar_face` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history sheet_extrudes_write_surface_features_only_for_new_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history shells_map_historical_input_faces_and_signed_direction` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history shells_require_their_own_historical_input_faces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history signed_axis_dimensions_keep_their_expression_and_drive_positive_magnitudes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history sketch_choice_keeps_required_profiles_but_not_reference_sketches` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history sketch_entity_distances_keep_expressions_driving_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history slanted_face_starts_and_ends_map_only_on_supported_targets` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history solid_edge_hole_types_keep_their_resolved_dimensions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history solid_edge_holes_keep_metric_threads_and_refuse_unresolved_entries` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history solid_edge_protrusions_and_cutouts_keep_through_all_extents` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:27981:64:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14519"

- `dutchman-solidcraft::history solidcraft_loft_volume_control_for_issue_792` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history solidcraft_region_centroids_are_refused_without_proven_interior_selections` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history solver_only_sketch_relations_are_counted_without_flattening` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_044_extrudes_require_a_planar_loop_and_source_proof` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_044_extrudes_use_host_measurements_without_profile_inference` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_044_independent_sketches_survive_an_earlier_blocker` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_044_older_targets_keep_the_legacy_sketch_bytes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_hole_arrays_refuse_unproven_entries_and_unsupported_placements` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spatial_holes_keep_their_entry_position_and_inward_direction` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history spheres_and_tori_become_solidcraft_primitives` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_does_not_guess_projection_or_tool_extension` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_does_not_use_final_faces_or_native_tools` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_maps_a_datum_plane_and_preserves_volume` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_maps_flat_tool_faces_to_their_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_refuses_old_targets_and_missing_input_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_refuses_tool_faces_it_cannot_extend_to_one_plane` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_face_history_refuses_unresolved_tool_faces_and_unextended_tools` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_non_blind_extrudes_keep_one_source_outcome_and_each_draft` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_object_and_through_all_keep_their_ends_and_refuse_intersection` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_object_ends_round_trip_like_one_symmetric_sweep` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_pieces_that_cannot_be_told_apart_are_not_selected_later` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history split_through_all_cuts_match_the_symmetric_volume` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history splitting_by_faces_of_the_final_model_is_refused_by_name` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history stored_geometry_alone_becomes_an_import_without_lost_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history stored_geometry_keeps_the_features_after_it` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history stored_geometry_without_bodies_is_refused_specifically` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history surface_revolves_of_open_curve_chains_take_them_as_curves` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history surface_revolves_short_of_a_full_turn_map` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history sweep_options_keep_their_units_and_result_mode` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history sweeps_solidcraft_would_build_differently_flatten_the_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history target_045_keeps_the_previous_compatible_history_document` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history target_046_keeps_the_previous_compatible_history_document` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history target_047_keeps_the_previous_compatible_history_document` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history target_048_keeps_the_previous_compatible_history_document` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history target_049_keeps_the_previous_compatible_history_document` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history target_050_keeps_the_previous_compatible_history_document` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history through_all_cuts_accept_unique_generated_result_bodies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history through_all_cuts_require_a_body_before_the_cut_in_ordinal_order` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history through_all_holes_drop_drill_points_on_every_target` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history through_next_extrudes_keep_fixture_geometry_without_input_faces` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history through_next_extrudes_require_input_geometry_and_result_replay` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history transform_faces_require_a_replay_proof` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history transition_geometry_absent_still_blocks_an_unmappable_cut` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history transition_geometry_changed_still_blocks_an_unmappable_cut` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history transition_geometry_unchanged_leaves_out_an_unmappable_cut_and_continues` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history translated_attached_plates_keep_rectangular_and_concave_base_edges` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history trimmed_annulus_narrower_than_merged_boundary_displacement_is_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history trimmed_belt_tooth_gap_maps_without_changing_existing_point_bytes` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history trimmed_narrow_annulus_and_its_disc_select_exactly_their_own_interiors` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history two_linear_stages_become_a_rectangular_pattern` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history two_sided_extrudes_reach_an_object_against_the_normal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history two_sided_plane_ended_extrudes_after_bodies_end_at_a_blind_distance` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unequal_chamfers_need_their_face_on_the_source_body_and_in_solidcraft` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unequal_partial_and_overlapping_revolve_sides_are_refused` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unequal_two_sided_full_turns_map_without_an_angular_start` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unproved_consumed_boolean_tools_remain_blocked_on_every_target` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unresolved_circular_trims_keep_a_named_reason` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unresolved_revolve_does_not_take_extra_regions_needed_by_later_cuts_and_a_fillet` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unresolved_revolve_inputs_name_the_missing_operand` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unresolved_revolve_keeps_construction_and_reference_helpers` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unsupported_end_combinations_keep_specific_refusals` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unsupported_hole_ends_have_specific_reasons` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unsupported_hole_forms_have_specific_reasons` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unsupported_modify_options_explain_what_stops_history` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history unsupported_plane_and_vertex_extrude_ends_name_the_blocker` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history used_datum_helpers_keep_the_resolved_dependent_sketch_and_replay` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history variable_fillet_generated_edge_without_radius_origin_keeps_source_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history variable_fillet_without_radius_origin_keeps_source_geometry` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history vertical_axis_angles_use_a_fixed_construction_axis_and_keep_the_parameter` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history virtual_relations_are_counted_and_inactive_or_disabled_relations_are_quiet` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history weighted_periodic_splines_name_solidcrafts_missing_weights` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history whole_regions_keep_their_boundaries_beside_a_notch_another_consumer_selects` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history whole_regions_keep_their_boundaries_beside_another_consumers_trimmed_regions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history whole_sketch_paths_require_one_non_construction_curve` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history whole_sketch_sheet_extrudes_keep_open_curves` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::history wider_trimmed_annulus_with_merged_centres_is_inside_source_and_written_regions` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/history.rs:116:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14452"

- `dutchman-solidcraft::topological_edges common::legacy::body::tests::body_fixtures_use_typed_design_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/tests/common/legacy_body.rs:160:53:`: called `Result::unwrap()` on an `Err` value: Error("target: unknown variant `body`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft::topological_edges common::legacy::dress_up::tests::dress_up_rows_deserialize_as_current_cadmpeg_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidcraft/tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidcraft::topological_edges common::legacy::preservation_tests::geometry_edits_preserve_the_original_design_records` — Fix: complete the replacement design fixture in legacy.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy.rs:1124:59:`: called `Result::unwrap()` on an `Err` value: "missing field `sketches` at line 1 column 758"

- `dutchman-solidcraft::topological_edges common::legacy::sweeps::tests::sweep_and_loft_payloads_use_the_locked_design_types` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman-solidcraft::topological_edges topological_body_arcs_use_the_shared_exact_circle_measurements` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14462"

- `dutchman-solidcraft::topological_edges topological_closed_chains_refuse_unproven_traversal_with_twist_and_scale` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14462"

- `dutchman-solidcraft::topological_edges topological_closed_sweep_paths_keep_the_traversal_refusal` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14462"

- `dutchman-solidcraft::topological_edges topological_histories_keep_the_original_position_when_the_source_cannot_be_compared` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14584"

- `dutchman-solidcraft::topological_edges topological_paths_keep_a_named_refusal_for_older_targets_and_missing_replays` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14462"

- `dutchman-solidcraft::topological_edges topological_paths_prove_every_edge_and_refuse_ambiguous_or_split_bodies` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14462"

- `dutchman-solidcraft::topological_edges topological_paths_refuse_disconnected_input_geometry_before_replay` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14462"

- `dutchman-solidcraft::topological_edges topological_sketch_wires_resolve_only_to_their_own_exact_curves` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14512"

- `dutchman-solidcraft::topological_edges unchecked_topological_histories_keep_the_original_visible` — Fix: preserve complete evaluation geometry in legacy_sketches.rs. Observed at `crates/dutchman-solidcraft/tests/topological_edges.rs:28:57:`: called `Result::unwrap()` on an `Err` value: "content: missing field `subds` at line 1 column 14584"

- `dutchman-solidworks tests::common::legacy::body::tests::body_fixtures_use_typed_design_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy_body.rs:160:53:`: called `Result::unwrap()` on an `Err` value: Error("target: unknown variant `body`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidworks tests::common::legacy::dress_up::tests::dress_up_rows_deserialize_as_current_cadmpeg_operations` — Fix: translate legacy picks to current typed native/resolved picks; projection limitations remain. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy_dress_up.rs:162:61:`: called `Result::unwrap()` on an `Err` value: Error("unknown variant `edge`, expected one of `entity`, `native`, `sketch`, `sketch_entity`, `spatial_sketch_entity`, `sketch_region`, `sketch_frame`, `datum`, `principal`, `feature`, `feature_result`, `container_result`, `template_input`, `component`, `publication`", line: 0, column: 0)

- `dutchman-solidworks tests::common::legacy::preservation_tests::geometry_edits_preserve_the_original_design_records` — Fix: complete the replacement design fixture in legacy.rs. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy.rs:1124:59:`: called `Result::unwrap()` on an `Err` value: "missing field `sketches` at line 1 column 758"

- `dutchman-solidworks tests::common::legacy::sweeps::tests::sweep_and_loft_payloads_use_the_locked_design_types` — Fix: qualify the sketch identity in legacy_sweeps.rs. Observed at `crates/dutchman-solidworks/src/../../dutchman-solidcraft/tests/common/legacy_sweeps.rs:324:60:`: called `Result::unwrap()` on an `Err` value: Error("identity is invalid: \"test:sketch#1\"", line: 0, column: 0)

- `dutchman::cli an_unchecked_partial_history_names_no_verify_only_when_it_was_passed` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman/tests/cli.rs:3331:52:`: called `Option::unwrap()` on a `None` value

- `dutchman::cli low_memory_keeps_editable_history_unverified_and_the_original_shape_visible` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman/tests/cli.rs:3386:5:`: assertion failed: !stopped.status.success()

- `dutchman::cli narrow_finds_the_first_failing_feature_and_says_each_step` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman/tests/cli.rs:3331:52:`: called `Option::unwrap()` on a `None` value

- `dutchman::cli narrow_resumes_after_it_is_killed_without_repeating_finished_trials` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman/tests/cli.rs:3386:5:`: assertion failed: !stopped.status.success()

- `dutchman::cli narrow_survives_a_feature_that_crashes_or_hangs_the_converter` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman/tests/mcp.rs:299:5:`: assertion failed: report["features"]["verdicts"][verdict].as_u64().unwrap() > 0

- `dutchman::mcp freecad_contents_matches_the_cli_report_without_writing_a_design` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman/tests/mcp.rs:299:5:`: assertion failed: report["features"]["verdicts"][verdict].as_u64().unwrap() > 0

- `dutchman::preflight freecad_planning_matches_the_build_feature` — Unresolved: Depends on restored decoded history; changing consumer assertions would conceal the history failure. Observed at `crates/dutchman-core/src/assembly.rs:8898:9:`: ["joint 1: it joins a component of another design"]
