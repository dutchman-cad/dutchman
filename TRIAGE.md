# Unfinished draft branches: which are still needed

**12 REBASE, 1 REWRITE, 8 CONTAINED, 4 DROP (25 branches, all available locally).**

Start with `partial-bodies-on-check`.

## How to read this

- Compared against `origin/main` `01ed7c391` and `port-061-next` `99141ae82` (one commit behind main: `bb2f2f89e`, #1786).
- Most branches sit on the cadmpeg switch, so their diff against main is mostly the switch itself, which the port already has. Rows cover each branch's own changes.
- "Trial merge" is a merge into `port-061-next` using a temporary object store. No refs or files changed.
- **Every CONTAINED row is contained in the port only, not in main.** It reaches users when #1583 lands.
- Code and tests were read, not built or run.
- For `railcore-1515-face-extrude`, `design-history-features-2` and `history-rollback-marker`, the local branch was used. It has 2026-12-02 merge and fix commits that origin lacks.

## Branches

| Branch | What changes for a user | Already in main or port | Left, not there yet | Verdict |
|---|---|---|---|---|
| face-extrude-on-1583 | Imported-base face extrudes that are not last convert when they match the stored result | Final-result check only (`prove_blends`, main and port) | `after_state.rs` (`state_after`, `carry`), `after_feature_fit`, 7 tests. Conflicts in `history/mod.rs`, `lib.rs`, `tests/history.rs` | REBASE |
| pin-main-tests | Fusion symmetric extrudes read per-side or total from a newer upstream cadmpeg | Port pins cadmpeg 0.7.8 (branch: 0.7.5). Missing measure is refused in `design_history/extent.rs`, test `symmetric_measures_require_explicit_finite_positive_amounts` (`66120c250`) | Only the older pin and its fixture fixes | DROP: the pin is superseded |
| retained-bytes-budget | Large designs can use up to half of free memory (4 to 32 GiB) and get a clear message at the limit | Per-worker archive cap (`archive_retained_budget`) and the user's limit clamp, main and port. Neither raises the 4 GiB ceiling | `retained_budget`, `retained_stop_message`, 2 tests, guide. Merges cleanly | REBASE |
| assembly-read-cache-memory | SolidWorks assemblies that reuse parts use less memory | Read cache exists but copies the model (`read_cached`) | `Rc` sharing, non-mutating `select_configuration`, 3 tests. Merges cleanly | REBASE |
| partial-bodies-on-check | One body failing the model check is left out with a loss note; the other bodies still convert | Nothing (`3b4d3a20f` recovers partial history, not bodies) | `recover_checked_bodies`, 4 tests, JSON docs. Conflicts in `decode.rs`, `docs/json.md` | REBASE |
| historical-snapshot-memory | Designs with several stored configurations use less memory | Nothing | 11 lines in `retain_configuration_geometry`. Merges cleanly | REBASE |
| port-base-feature | A Base Feature whose feature keeps several stored bodies imports in place instead of stopping history | Single stored body case (`history/base.rs` `history_body`) | `state_of` selection, 3 tests, docs. Merges cleanly | REBASE |
| port-combine | No new behavior found: the branch is tests and docs for Combine with exact body identities | Appears handled by `design_history/body.rs` `input_bodies` (`72e9bcb0f`); not proven without the tests | 2 tests (`combine_resolves_exact_bodies…`, `combine_keeps_a_named_reason…`), docs. Append conflict in `tests/history.rs` | REBASE (test coverage) |
| design-layer-profiles | Lofts keep holes in sections; more extrude profiles with holes are recognized | Resolved face sections only (`loft.rs`); holes still refused | Loft holes and face targets, all-loops candidate in `infer.rs`, 3 tests. One conflict in `loft/tests.rs` | REBASE |
| design-layer-appearance | Face colors survive renamed faces | Nothing | `same_trim` recovery in `history/faces.rs`, 2 tests. Merges cleanly | REBASE |
| profile-railcore-main | Nothing: a temporary CI workflow that times RailCore on main | Not present | The workflow, marked "Temporary" in its own header | DROP: a one-off measurement |
| alibre-hole-targets | Holes convert when their targets are every input body, or unread with one input body | Port `da95f3699`, `7bcd0c97a`: `ops.rs` `all_input_bodies`, `hole.rs` `unread_target_body`; tests `explicit_hole_targets_require_the_complete_unique_input_body_set`, `unread_hole_body_target_requires_one_stored_input_body` | Nothing | CONTAINED |
| alibre-blend-writer | All of `alibre-blend-picks`, plus curvature fillets on edges named by two generated faces | The blend-picks part (see that row) | `6aced0710`: the port still refuses `faces_edge` with curvature (`history/blend.rs`). Add the planar-geometry proof and `named_curvature_edges_require_planar_sides_and_ends`. Take only that commit | REBASE |
| alibre-switch-protected | Keeps editable profiles and face proofs through the switch | Port `1650bec1c`: `tests/common/legacy.rs` `restore_closed_profiles` with test `reference_loops_keep_identities_and_refuse_open_or_branched_lines`; `legacy_sweeps.rs` `historical_edge_rails_keep_resolved_identities_in_typed_picks` | Nothing (trial merge only adds a second copy of one test module) | CONTAINED |
| onshape-design-route | Onshape Part Studio history goes through cadmpeg | Port `679111817`; tests in `dutchman-core/tests/onshape_design.rs`, e.g. `sketch_extrude_and_fillet_come_from_the_design_layer`, `a_bundle_the_codec_refuses_falls_back_to_the_in_tree_reader_with_the_reason` | Nothing (trial merge equals the port) | CONTAINED |
| alibre-blend-picks | Blends resolve edges named by two faces, keep annotated picks and bind parameter values | Port `1ade7810f`: `ops.rs` `named_blend_edges_resolve_even_with_informative_native_text`, `bounded_blend_picks_survive_input_states_without_legacy_geometry`, `blends_resolve_parameter_dimensions_without_evaluating_expressions`; `blend.rs` `bounded_generated_faces_resolve_only_unique_input_adjacency`; `parameters/tests.rs` `a_binding_finds_its_parameter_in_every_scope_and_id_form` | Nothing. The port requires SolidCraft 0.60.0 for face-named edges (branch: 0.46.0) | CONTAINED |
| alibre-asm | Alibre assemblies (`.AD_ASM`) convert | Port `1ade7810f`: `alibre_companions.rs` and its 5 tests; `tests/alibre.rs` `a_two_part_assembly_places_both_components_from_the_files_beside_it` and 3 more; docs and changelog fragment | Nothing | CONTAINED |
| sw-sheet-map | Typed SolidWorks sheet-metal operations reach the history mappers | Port `1ade7810f`: `history/sheet.rs`, tests `template_resolves_rule_by_identity`, `rule_preserves_thickness_radius_and_factor`, `rule_refuses_missing_thickness_unknown_radius_and_allowance` | Nothing (the other commit is a one-off pin measurement) | CONTAINED |
| inv-corner-seam | An Inventor sheet-metal corner seam becomes SolidCraft's Corner Join | Port `1ade7810f`: `history/corner_join.rs`, its 5 tests incl. `the_writer_needs_a_release_with_corner_join` | Nothing. The port gates it at 0.60.0 (branch: 0.51.0) | CONTAINED |
| fc-resolved-edge-picks | FreeCAD 1.1.4 fillet and chamfer picks bind to their stored input edges | Port matches native picks by stored name or witness (`ops.rs`), not by `resolved` edge alone | Binding a resolved native edge with no name or witness. Picks are now projected in `design_history/ops.rs`, so the branch's `input_edges.rs` and `blend.rs` hook is the wrong place; redo it there with its test | REWRITE |
| cut-unread-bodies | Stops a cut with unread chosen bodies instead of cutting every body | Port enforces it at projection: `ops.rs` `extrude_op` / `operation_of` refuse any target set that is not all, a proven complete set, or unread with exactly one input body; `sweep.rs` refuses unread targets | Nothing to apply. The branch would also refuse the one-body case the port accepts | DROP: replaced by the projection rule. No port test names the unread multi-body cut; worth adding |
| history-stored-states | Base features and face extrudes use stored body states | Base body from the feature's own stored state (`base.rs` `history_body`) | Base import from the state just before the first later change; `current_evaluation_supplies_the_base_before_a_move`. Use `design_history::states`, not the branch's resolver. Drop its face-extrude half (`face-extrude-on-1583` covers it) | REBASE |
| railcore-1515-face-extrude | RailCore 1515 extrusions convert: end face of an imported body, rings, split edges, chains | Nothing; the port states it never picks the opposite end face | About 890 lines with tests. 5 conflict hunks in `extrude.rs`, `face_profile.rs`, `history/mod.rs` | REBASE |
| design-history-features-2 | Holes, patterns, sheet walls and straight-edge blends from the design layer | Port has `design_history/{hole,pattern,sheet}.rs` with tests and witness blends in `ops.rs`. Through-all both ways: `extent.rs`, `two_unbounded_ends_keep_a_symmetric_extrude` (`259e568c4`) | Its projection code. The loss codes `thread-not-projected` and `sheet-metal-rule-not-projected` do not exist in the port | DROP: replaced by the port's projection |
| history-rollback-marker | The source's rollback bar becomes SolidCraft's timeline marker | Port `1ade7810f`: `history/mod.rs` `rollback_position`, `timeline_marker`; `document.rs` writes `marker`; tests `a_rollback_bar_becomes_the_timeline_marker_and_the_later_features_stay_live`, `the_body_at_the_marker_is_the_one_the_replay_is_checked_against` | Nothing | CONTAINED |

## Ranking of REBASE and REWRITE

The code and tests give **no design counts**. This order is a judgment from how wide each trigger is and how bad the failure is today.

| Rank | Branch | Who it helps |
|---|---|---|
| 1 | partial-bodies-on-check | Any multi-body design with one bad body: today the whole file fails |
| 2 | retained-bytes-budget | Any design needing more than 4 GiB: today it fails |
| 3 | face-extrude-on-1583 | Imported-base designs with a face extrude before the last feature |
| 4 | railcore-1515-face-extrude | The one row with a named public design (RailCore) |
| 5 | port-base-feature | Fusion Base Features with several stored bodies: history stops today |
| 6 | fc-resolved-edge-picks (REWRITE) | FreeCAD 1.1.4 fillets and chamfers |
| 7 | design-layer-profiles | Fusion lofts and extrudes with holes in profiles |
| 8 | history-stored-states | Base Features changed later by a move or similar |
| 9 | alibre-blend-writer | Curvature fillets on face-named edges |
| 10 | design-layer-appearance | Colors only |
| 11 | assembly-read-cache-memory | Memory only, repeated SolidWorks parts |
| 12 | historical-snapshot-memory | Memory only, multi-configuration designs |
| 13 | port-combine | No design: tests and docs |

`face-extrude-on-1583` and `railcore-1515-face-extrude` both change how base face extrudes are judged. Land them one after the other.

## Next step

Merge `partial-bodies-on-check` into a branch off `port-061-next` and resolve `decode.rs` and `docs/json.md`.
