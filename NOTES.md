# Regression fixes since 805a7b42

Tests and expectations are unchanged. No native decoding or writer version gates change.

| Test | Cause | Production fix |
| --- | --- | --- |
| `assembly::tests::a_repeated_component_leaves_out_a_sketch_when_both_instances_fit` | Ordered design containers omit the now-required `folders` collection. | Default missing ordered-container folders to an empty array before CADIR deserialization. |
| `assembly::tests::a_repeated_component_leaves_out_a_sketch_when_neither_instance_fits` | Same omitted folders field. | Same input compatibility normalization. |
| `assembly::tests::a_revolute_whose_parts_turn_on_its_axis_holds_them_as_built` | `read_for_export` replaced the joint projection but omitted the legacy limit discriminant, so the assembly mapper treated a bounded range as one-sided. | Tag exported bounds after reading both neutral bounds and retained source settings. |
| `design_history::sketch::selection_tests::selected_regions_keep_holes_and_consumer_identity` | Hole-free regions were rewritten as profile indices, losing the region operand shape for that consumer. | Keep whole regions as regions, including those without holes. |
| `dutchman-freecad::tests::cadir_supplements_keep_the_converted_frame_sense` | The joints-only design omits the now-required `sketches` collection. | Default missing design sketches before deserialization, allowing the existing frame-sense projection to run. |
| `dutchman-solidcraft::assembly::a_grounded_joint_fixes_its_occurrence_and_keeps_the_revolute_joint` | Scope grounding was appended after timeline joints; preserving design order in assembly exposed the reversed order. | Stably place ground rows first in joint projection, retaining movable-joint timeline order. |
| `dutchman-solidcraft::assembly::revolute_and_slider_joints_are_written_with_their_motion` | Exported bound objects lacked their range tag. | Restore range/minimum/maximum tags for both neutral limits and source settings. |
| `dutchman-solidcraft::history::curves_bounding_no_profile_a_feature_uses_are_written_as_construction` | Rewriting a hole-free region to profile indices selected the curves mapping instead of the existing whole-region mapping. | Preserve the region operand so the existing one-loop mapping emits `all`. |
| `dutchman-solidcraft::history::overlapping_crossing_curves_keep_the_refusal` | The profile-index path falls back to whole-sketch mapping when splitting fails and every loop is selected, bypassing the explicit-region refusal. | Preserve explicit regions so failed crossing splits retain their refusal. |

The broader joint relation, independent bound, offset, contour and historical-face support stays in place. The profile-index mapper remains available for actual profile-index operands; design region picks retain their original meaning.

Validation: `cargo fmt --all --check`, `python3 scripts/changelog.py check`, `python3 scripts/check-test-accept.py`, and `git diff --check` passed. `python3 scripts/check-version-gates.py --base HEAD` was blocked by network DNS resolution (`Temporary failure in name resolution`). No builds or tests were run: this brief requires CI to run them. All nine regression tests remain to be executed in CI, along with the surrounding core, FreeCAD and SolidCraft suites.
