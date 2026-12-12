# Design-layer migration: non-history failures

All entries below preserve the original assertions and expected values. Fixes are
source-reviewed only; cargo tests are prohibited on this lane and must run in CI.
The pinned source inspected is cadmpeg 5f5928f3348de97b74fa18ac789db7a1385a3fad.
No files in tests/common or history.rs have been edited.

“Patched” means a cause has been addressed, not that the test has passed.
“Unresolved” means this patch does not complete that portion of the brief.

- `dutchman::appearance_losses appearance_causes_are_counted_without_design_identifiers` — Unresolved: STEP omission/body naming and appearance attribution differ after the pin switch. The assembly excerpt names step/topology.shell-omitted-unclassified-face; saved wire tests receive body_names where none was expected. No expectation relaxed. Requires reviewing pinned STEP writer output and body provenance before changing writer policy.

- `dutchman::cli an_unchecked_partial_history_names_no_verify_only_when_it_was_passed` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman::cli low_memory_keeps_editable_history_unverified_and_the_original_shape_visible` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman::cli narrow_finds_the_first_failing_feature_and_says_each_step` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman::cli narrow_resumes_after_it_is_killed_without_repeating_finished_trials` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman::cli narrow_survives_a_feature_that_crashes_or_hangs_the_converter` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman-core assembly::tests::a_design_inserted_into_this_one_is_placed_and_joined_as_a_whole` — Patched test IR: an external leaf connector was converted into a joint on the nested leaf. Build the connector on the containing insertion and compose the leaf transform into its frame, preserving movement of the whole inserted design.

- `dutchman-core assembly::tests::a_folded_fusion_root_keeps_the_history_no_component_owns` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::a_native_selection_of_the_same_sketch_does_not_stop_the_instance_check` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::a_repeated_component_carries_a_sketch_at_the_only_fitting_instance` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::a_repeated_component_checks_every_curve_for_a_whole_sketch_selection` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::a_repeated_component_leaves_out_a_sketch_when_both_instances_fit` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::a_repeated_component_leaves_out_a_sketch_when_neither_instance_fits` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::a_repeated_component_uses_region_boundaries_to_place_a_sketch` — Patched test IR: design region BoundaryUse accepts entity and optional fragment, not reversed/interval. Emit whole-entity boundaries for these full-curve recipes, and supply all required scope fields. Shared product helper now uses an external crate name so path-included integration tests compile.

- `dutchman-core assembly::tests::historical_face_metadata_carries_the_sketch_and_preserves_the_face_fallback` — Partially patched test IR: the fallback native target carried the removed codec/value payload; it now uses the pinned unread native target shape. Unresolved: this test subsequently rewrites model-view source_properties, which from_value discards. Its historical-face metadata needs an equivalent design-layer representation before the original expectation can pass.

- `dutchman-core design_history::extent::face_operand_tests::current_faces_do_not_require_or_replace_input_topology` — Patched code: historical face lookup diagnosed a multi-face pick before noticing the absent input state. Check for the required input topology first; current-face resolution is unchanged.

- `dutchman-freecad tests::cadir_joint_families_and_independent_bounds_are_mapped` — Patched test IR: joint-only design replacement omitted mandatory arenas (first error: sketch_entities). Seed it from serialized empty CadIr.design, then replace scopes, containers and features.

- `dutchman-freecad tests::cadir_supplements_keep_the_converted_frame_sense` — Patched test IR: joint-only design replacement omitted mandatory arenas (first error: sketch_entities). Seed it from serialized empty CadIr.design, then replace scopes, containers and features.

- `dutchman-freecad tests::freecad_refusals_stop_the_prefix_and_keep_later_sketches` — Unresolved: these rewrite legacy model-history rows through the excluded tests/common adapter. Assertions concern suffix refusal wording and later-sketch mapping; changing expectations is not justified. Recheck after adapter fixes; no edits to shared adapter made here.

- `dutchman-freecad tests::joint_attachment_offsets_grounding_and_operand_refusals_are_explicit` — Patched test IR: joint-only design replacement omitted mandatory arenas (first error: sketch_entities). Seed it from serialized empty CadIr.design, then replace scopes, containers and features.

- `dutchman-freecad tests::joints_core_left_out_are_reported_only_when_the_macro_cannot_build_them` — Patched test IR: joint-only design replacement omitted mandatory arenas (first error: sketch_entities). Seed it from serialized empty CadIr.design, then replace scopes, containers and features.

- `dutchman-freecad tests::partial_history_keeps_pad_and_sketch_beside_the_final_step` — Unresolved: these rewrite legacy model-history rows through the excluded tests/common adapter. Assertions concern suffix refusal wording and later-sketch mapping; changing expectations is not justified. Recheck after adapter fixes; no edits to shared adapter made here.

- `dutchman-freecad tests::shared_mapping_failure_keeps_later_sketches_but_no_later_solids` — Unresolved: these rewrite legacy model-history rows through the excluded tests/common adapter. Assertions concern suffix refusal wording and later-sketch mapping; changing expectations is not justified. Recheck after adapter fixes; no edits to shared adapter made here.

- `dutchman-freecad tests::unsupported_joint_families_and_fixed_limits_have_specific_notes` — Patched test IR: joint-only design replacement omitted mandatory arenas (first error: sketch_entities). Seed it from serialized empty CadIr.design, then replace scopes, containers and features.

- `dutchman::mcp freecad_contents_matches_the_cli_report_without_writing_a_design` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman::preflight freecad_planning_matches_the_build_feature` — Patched code for the reported FreeCAD flattening cause: explicit alternate loop nesting is the mapper’s existing nesting rule, so allow it for extrusions/revolutions. Other nesting rules retain their named refusal. CLI narrowing, MCP verdicts and preflight require CI confirmation.

- `dutchman-solidcraft::assembly an_unwritable_sibling_keeps_the_written_bodys_appearance` — Unresolved: STEP omission/body naming and appearance attribution differ after the pin switch. The assembly excerpt names step/topology.shell-omitted-unclassified-face; saved wire tests receive body_names where none was expected. No expectation relaxed. Requires reviewing pinned STEP writer output and body provenance before changing writer policy.

- `dutchman-solidcraft::assembly saved_wire_edges_keep_the_solid_appearance_in_each_placement` — Unresolved: STEP omission/body naming and appearance attribution differ after the pin switch. The assembly excerpt names step/topology.shell-omitted-unclassified-face; saved wire tests receive body_names where none was expected. No expectation relaxed. Requires reviewing pinned STEP writer output and body provenance before changing writer policy.

- `dutchman-solidcraft::assembly saved_wire_edges_keep_the_solid_bodys_original_name` — Unresolved: STEP omission/body naming and appearance attribution differ after the pin switch. The assembly excerpt names step/topology.shell-omitted-unclassified-face; saved wire tests receive body_names where none was expected. No expectation relaxed. Requires reviewing pinned STEP writer output and body provenance before changing writer policy.

- `dutchman-solidcraft::helpers a_point_used_by_a_resolved_coordinate_system_keeps_history` — Unresolved: these read native FreeCAD recipe fixtures, not locally authored IR. Datum dependency/binder projection differs from the old helper view (NotNeeded versus Blocked, or missing binder outcome). The brief’s missing-sketch_entities diagnosis does not describe these excerpts. Expectations preserved; requires design provenance/dependency mapping investigation.

- `dutchman-solidcraft::helpers shape_binder_source_plane_is_carried_in_the_attached_sketch` — Unresolved: these read native FreeCAD recipe fixtures, not locally authored IR. Datum dependency/binder projection differs from the old helper view (NotNeeded versus Blocked, or missing binder outcome). The brief’s missing-sketch_entities diagnosis does not describe these excerpts. Expectations preserved; requires design provenance/dependency mapping investigation.

- `dutchman-solidcraft::helpers unused_coordinate_system_does_not_flatten_a_pad` — Unresolved: these read native FreeCAD recipe fixtures, not locally authored IR. Datum dependency/binder projection differs from the old helper view (NotNeeded versus Blocked, or missing binder outcome). The brief’s missing-sketch_entities diagnosis does not describe these excerpts. Expectations preserved; requires design provenance/dependency mapping investigation.

- `dutchman-solidcraft::helpers used_point_reports_the_missing_dependent_placement` — Unresolved: these read native FreeCAD recipe fixtures, not locally authored IR. Datum dependency/binder projection differs from the old helper view (NotNeeded versus Blocked, or missing binder outcome). The brief’s missing-sketch_entities diagnosis does not describe these excerpts. Expectations preserved; requires design provenance/dependency mapping investigation.

- `dutchman-solidcraft::helpers used_subshape_binder_reports_missing_source_geometry` — Unresolved: these read native FreeCAD recipe fixtures, not locally authored IR. Datum dependency/binder projection differs from the old helper view (NotNeeded versus Blocked, or missing binder outcome). The brief’s missing-sketch_entities diagnosis does not describe these excerpts. Expectations preserved; requires design provenance/dependency mapping investigation.

- `dutchman-solidcraft history::sketch::tests::a_decoded_fusion_sketch_matches_its_golden_copy` — Patched code: design SketchRelation::Distance was dropped as a native relation. Project entity operands, axis and bound parameter into distance_loci/horizontal_distance/vertical_distance. Golden unchanged; added projection regression coverage.

- `dutchman-solidcraft::topological_edges topological_body_arcs_use_the_shared_exact_circle_measurements` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_closed_chains_refuse_unproven_traversal_with_twist_and_scale` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_closed_sweep_paths_keep_the_traversal_refusal` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_histories_keep_the_original_position_when_the_source_cannot_be_compared` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_paths_keep_a_named_refusal_for_older_targets_and_missing_replays` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_paths_prove_every_edge_and_refuse_ambiguous_or_split_bodies` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_paths_refuse_disconnected_input_geometry_before_replay` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges topological_sketch_wires_resolve_only_to_their_own_exact_curves` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::topological_edges unchecked_topological_histories_keep_the_original_visible` — Deferred to tests/common work: legacy_sweeps.rs constructs PickTarget::Edge, which the pinned design selection enum no longer has. The test file authors legacy IR, but the incompatible design IR is generated inside the excluded adapter. No local workaround added.

- `dutchman-solidcraft::history curves_bounding_no_profile_a_feature_uses_are_written_as_construction` — Patched code: whole_loops_as_profiles erased region semantics for extrusion/revolution consumers, bypassing construction/crossing checks. Keep selected regions in swept_profile; sweep/loft selection keeps its separate profile-index conversion.

- `dutchman-solidcraft::history overlapping_crossing_curves_keep_the_refusal` — Patched code: whole_loops_as_profiles erased region semantics for extrusion/revolution consumers, bypassing construction/crossing checks. Keep selected regions in swept_profile; sweep/loft selection keeps its separate profile-index conversion.

## Checks

- cargo fmt --all: passed.
- git diff --check: passed.
- python3 scripts/changelog.py check: passed after correcting the fragment heading.
- Cargo compilation and tests: not run, as explicitly required by the brief.
- Added unit coverage for distance axes/parameter bindings and alternate nesting.
- CI still needs core, FreeCAD, CLI/MCP/preflight, SolidCraft assembly/helper/topology,
  and the two named history regressions. No buildq job was started.

## Completion limitation

This is a partial patch. The unresolved entries above are not fixed or waived.
In particular, native helper behavior and STEP appearance/body naming need further
implementation investigation; this lane has not established that their expectations
are wrong. Shared adapter entries are assigned to tests/common work by the brief.
