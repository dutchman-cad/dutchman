# SolidCraft 0.18.2 assembly failures at 1726275f

No test expectations were changed. These are source diagnoses and proposed fixes;
runtime success remains unverified until draft CI runs assembly.rs with 0.18.2.

| Test | Cause and change |
| --- | --- |
| common::legacy::dress_up::tests::body_seeds_and_refused_scale_layout_remain_typed | Adapter pluralized body as bodys, refusing the body seed. Use bodies in both direct and resolved selections. |
| common::legacy::face_extent_schema_tests::face_limits_and_origins_use_typed_design_operands | Adapter emitted faces beside the ExtrudeOrigin tag. Put faces and offset under value, matching the pinned enum's adjacent tagging. |
| common::legacy::body::tests::body_fixtures_use_typed_design_operations | Move-face direction and distance retained JSON integers; typed serialization emits f64. Convert those operands to f64 without changing their values. |
| an_assemblys_own_sketches_are_kept_hidden_in_the_design | Production counted every design-scope owner as an unwritten component, including the root/synthetic scope. Count only actual non-file product definitions. Placement and hidden assertions already passed in the supplied log. |
| a_sketch_a_component_owns_is_written_once_under_it_and_the_rest_stay_at_the_root | Same root ownership report defect; use the same production correction. Earlier geometry, ownership and visibility assertions passed. |
| a_sketch_of_a_component_without_bodies_sits_under_that_component | Same report defect inflated the unwritten-owner count with the loose sketch's root scope. Ghost remains counted because it is a real embedded definition. Earlier placement assertions passed. |
| reflection_flattens_only_the_mirrored_definitions_history | Adapter translated stored_geometry as native and left output-only features in the default scope. Translate stored bodies explicitly and infer component ownership from outputs. Stored-state creation also no longer abandons a feature merely because the final geometry has unrelated sibling bodies. This retains the history that the existing mirrored-history warning detects. |
| saved_wire_edges_keep_the_solid_bodys_original_name | Production STEP naming only replaced cadmpeg_model; the new writer can retain a source product id. Normalize a single-product component restatement's product id to its historical sanitized component name, so appearance keys and the STEP import agree. Also repair stored adapter handling as above. |
| an_unwritable_sibling_keeps_the_written_bodys_appearance | Same STEP import-name regression, plus stored-state adapter refusal of unrelated bodies. Filter stored body records to the feature's outputs rather than discarding its entire evaluation. Existing unwritable-body warning and color expectations stay intact. |
| joint_offsets_keep_the_written_snaps_closed | Adapter conflated slider motion distance and independent axial translation; design projection deliberately returns slider translation z=0 to avoid applying motion twice. Carry independent translation in connector B's local axial origin, retaining motion distance in the design offset. Production joint projection remains unchanged. |

The existing id-order handling was retained. All fixtures remain synthetic.

Validation: cargo fmt --all and --check passed; git diff --check passed.
python3 scripts/changelog.py check passed after correcting the fragment heading
to the repository-required Assemblies heading. Added a focused
STEP naming regression covering retained product ids and multiple products.
No build or runtime test was run on fleet (only cargo fmt is permitted here).
Still required in CI: assembly integration tests, including shared adapter tests,
with SOLIDCRAFT_CLI pointing to 0.18.2; targeted dutchman-core joint tests.
Changes are unstaged and uncommitted for the draft workflow.
