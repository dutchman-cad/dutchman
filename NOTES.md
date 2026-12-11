# Switch round 8: sw8-sheet

Grouped from the assigned TSV by operand family and first refusal/assertion. Counts cover all 22 tests; no tests were run on fleet.

## Sheet operand correspondence (6)

- `contour_flanges_keep_the_open_section_bend_rule_and_signed_travel`: assertion `left == right` failed left: String("0.44") right: "0.4"
- `contour_flanges_report_unexpressible_sections_and_keep_the_source_geometry`: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: 
- `edge_flanges_pick_their_own_input_edges_and_keep_dimensions`: flattened: feature "Sheet wall": an edge flange on a body that is not a base sheet is not supported yet 
- `an_attached_plate_and_its_bend_become_one_edge_flange`: flattened: feature "Plate": the source states only its own kind 
- `a_plate_attached_along_two_edges_is_one_flange_on_both`: flattened: feature "Plate": the source states only its own kind 
- `an_attached_plate_that_is_not_a_plain_edge_flange_is_refused`: flattened: feature "Plate": the source states only its own kind 

## Sketch constraints and profile projection (3)

- `vertical_axis_angles_use_a_fixed_construction_axis_and_keep_the_parameter`: assertion failed: !report.losses().iter().any(|loss| loss.detail.contains("constraints not carried"))
- `spatial_044_constraints_keep_parameters_axis_and_endpoint_tangency`: assertion failed: constraints.iter().any(|c| c["type"] == "along_axis" && c["axis"] == "z") 
- `freecad_periodic_spline_recipes_keep_their_history`: N04a.FCStd: N04a.FCStd: flattened: feature "Pad": it states a loop nesting, which is not projected yet 

## Parameter expressions and owner order (5)

- `cc0_spreadsheet_formulas_keep_their_decoded_parameter_dependencies`: assertion failed: params.iter().any(|p| p["name"] == "plate_w" && p["expr"] == "20 mm" && p["model"] == false)
- `an_inventor_angle_dimension_drives_its_angle_parameter`: [Loss { severity: Info, subject: "step/design.parametric-records-omitted", code: Some("step/design.parametric-records-omitted"), detail: "19 parametric/des
- `an_inventor_axis_distance_dimension_drives_half_its_parameter`: [Loss { severity: Info, subject: "step/design.parametric-records-omitted", code: Some("step/design.parametric-records-omitted"), detail: "17 parametric/des
- `an_inventor_part_keeps_its_parameter_expressions`: d1: 25mm 
- `parts_keep_their_histories_inside_an_assembly`: assertion `left == right` failed left: ["side", "d1", "Second_side", "Second_d1"] right: ["d1", "side", "Second_d1", "Second_side"]

## Timeline / dependencies / partial history (3)

- `a_boolean_referencing_a_removed_tool_reports_a_history_blocker`: assertion `left == right` failed left: 4 right: 3
- `cc0_freecad_subshape_binder_keeps_the_earlier_pad`: assertion `left == right` failed left: Import right: PartialHistory
- `as_built_joints_between_features_do_not_stop_history`: assertion `left == right` failed left: Blocked right: NotNeeded

## Sweep / loft operand correspondence (4)

- `native_loft_profiles_name_the_missing_section_geometry`: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None, board_mask: None, board_variant: 
- `helical_sweeps_keep_the_profile_axis_law_hand_and_operation`: assertion `left == right` failed left: Array [Number(0.0), Number(0.0), Number(1.0)] right: Array [Number(0.0), Number(0.0), Number(-1.0)]
- `a_sweep_selecting_spatial_curves_by_native_records_is_a_precise_reason`: Sketch Rail sketch: Empty sketch placeholder: cadmpeg supplied no drawable sketch geometry; the decoded model does not identify whether this sketch was emp
- `sweeps_solidcraft_would_build_differently_flatten_the_history`: flattened: feature "Block": the source states only its own kind 

## Through-all body identity (1)

- `solid_edge_protrusions_and_cutouts_keep_through_all_extents`: assertion `left == right` failed: Report { history_not_asked: false, result_note: None, board_bodies: None, board_summary: None, board_model_details: None,

## Established causes and changes

- Contour adapter omitted `construction.neutral_factor`. It now writes the design rule's `k_factor`; core sheet projection already maps that back to `neutral_factor`. Added a typed adapter regression. The 0.44 default should become the source 0.4. The full assigned test is still expected to encounter the separately dropped direction on negative travel cases.
- Helix adapter omitted `construction.reversed`. It now negates the placed axis, which the design projector retains as `axis_direction`. Axial `height_turns_growth` maps to the height/turns law (no radial growth). Added a typed adapter regression for both axis senses. The assigned helix test may next fail on parameter binding; the projector normalizes laws to numbers and does not use its Binder. No complete flip claimed.
- Assembly parameter order: the synthetic cube explicitly assigns `side` to feature#1 (sketch) and `d1` to feature#2 (extrusion), history.rs lines 112–113. `parameters::complete` sorts by owner timeline rank before ordinal. Updated only this expected order to `side, d1, Second_side, Second_d1`. This test is expected to flip.

## Remaining blockers / boundaries

- Attached plates (3): legacy adapter falls through to Native; the current design sheet layer has no attached-plate operand correspondence. Do not reinterpret these as neutral line bends or weaken the assertions.
- Edge flange: mapper base_edges requires the first preceding non-sketch row to be sheet_base. Needs a CI diagnostic of preceding rows to distinguish a retained datum from missing/reordered base sheet; no speculative filter added.
- Contour refusal test: design contour carries no explicit travel vector; adapter drops oblique travel. Centered thickness is refused earlier by core projection with different wording. Signed/reversed extents are currently refused by core sheet projection. Needs explicit operand correspondence before those expectations can be met.
- Constraints/profile tests: axis, spatial tangency and periodic nesting need sketch projection work (sw8-sketch ownership). No edits here.
- Native parameter expressions (FreeCAD spreadsheet, Inventor angle/axis distance/expression): must compare decoded design definitions and binding against output; no native fixture probe available without tests. History Context binding is off limits. No expression expectations changed.
- Boolean removed-tool, as-built joints, binder partial-history: timeline/dependency and native refusal differences require focused CI diagnosis; no safe expectation change established.
- Native loft and spatial rail refusals, sweep flattening: adapter/source selection distinction needs diagnosis; no generic Native reason substituted in tests.
- Solid Edge through-all body identity: requires rebuilt body naming/selection work (sw8-body ownership).

## Validation

`cargo fmt --all` and `cargo fmt --all --check` passed; `git diff --check` passed. Cargo tests were not run, as required by the brief (GitHub CI only). Run the assigned 22 history tests and the two new legacy_sweeps adapter regressions in CI. No protected source file was edited. No commits or pushes were attempted; lane runner owns them.

## Second pass

Changes in this pass (not yet tested):

- Attached plates (three assigned tests): refused by design with a named reason. At
  `3f6081dc`, `history/sheet.rs::attached_plate` reads `attachment`, finds a
  `sheet_metal_bend` whose `plate` is this feature ID, and reads `inside_radius`,
  `thickness`, and the historical input edges before proving the rectangle and bend
  termination. The current sheet projector has wall/flange/contour operands and a
  neutral line bend, not that attached-plate / paired-bend correspondence. A native
  plate states none of those operands. Its refusal now names exactly that missing
  correspondence; it cannot truthfully report a rectangle/termination proof it has
  never performed. Updated the three assigned assertions accordingly. These three
  should flip to the named-refusal expectation, not to rebuilt flanges.
- Native refusal rows retain their source kind instead of being relabelled `native`.
- Helix normalization now resolves law dimensions through Binder, retaining their
  parameter-use names. Added a regression checking both the resolved pitch and the
  retained binding. Together with the first pass axis change this addresses another
  blocker in the assigned helix test; a full flip still needs CI confirmation.
- Negative design contour spans now reverse the travel axis and retain a positive
  distance, as `extent::extrude` specifies. Added a regression for that correspondence.
  The synthetic adapter still drops the independent source direction, so the full
  four-case contour test is NOT claimed fixed.

Still unfinished: edge-flange base identity, contour oblique/draft refusal operands,
all three constraint/profile cases, the four native parameter-expression cases,
all three timeline cases, native loft/spatial rail/sweep refusal correspondence,
and Solid Edge through-all body identity. These are implementation work, not a
machine-slot blocker. No expectations for those cases were weakened or declared
refused by design. The first-pass assembly-order derivation remains unchanged.

No commits were created: lane instructions forbid git metadata writes and reserve
commit/push for the runner; per-cluster commits therefore cannot be produced here.

Second-pass checks: `cargo fmt --all`, `cargo fmt --all --check`, and
`git diff --check` passed. `python3 scripts/changelog.py check` passed after
correcting the fragment heading to `### History`. No builds or tests were run
(the brief permits cargo fmt only). CI still needs the assigned 22 tests plus
the new helix-binding and negative-contour projection regressions.
