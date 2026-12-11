# Notes: Creo design-history mapping

Source of each message:
- "CADIR v11 design-only history is not mapped" (DESIGN_ONLY_UNMAPPED, dutchman-solidcraft history/mod.rs) is only the wrapper: it fires when `design_history::project` returns `None`; the real reason is the `design-history/not-projected` report entry.
- "defined entities are not projected yet" came from `design_history/sketch.rs::entity_row`, which refused every `EntityDefinition::Defined`.

What cadmpeg's Creo v11 decoder states (pinned rev, `design_v11.rs`, `sketches.rs`):
- The scope has TWO roots when sections exist that no feature lists: the ordered timeline and an unordered group of section-owner features. `timeline::order` refused any scope with more than one root ("only one timeline is projected"), so the whole history was declined. That is the likely cause of (a) (P10a/b, S02d/e); I could not confirm it on those files (no Creo files here).
- Entities with an unread kind are `Defined { form: Native("creo:..."), solved: None }`: no curve at all (saved_dummy, datum points). (b).

Changes:
- timeline.rs: a scope of one timeline plus root groups of sketch owners projects the timeline, then the groups. Two timelines, or a group holding a non-sketch, still decline with the old reason.
- sketch.rs: a defined entity with a solved curve projects that curve (construction as stated); one with no curve has no row (not needed: nothing to read) and mod.rs reports `design-history/entity-without-geometry` naming each entity and its form. Text and block-instance forms are still refused with their own reason.

Caveats:
- No cargo here and buildq refuses public code: the new tests (design_history/tests.rs, last five) have not run; GitHub CI is the first run.
- A profile region or constraint that names an entity left without a row will be refused by the mapper with its own reason; not seen on the Creo files.
- If (a) persists after this, the reason is in the `design-history/not-projected` entry of the report for those files.
- No edit was needed in json.rs, ops.rs blend code, edge_picks.rs or the solidcraft history blend/face_profile/mod.rs.

# Switch round 7, part rest: failing tests by root cause

96 tests in this part, grouped by `cluster.py` (panic text, file, fixture helper). Nothing was
compiled or run here (no cargo); the "expected to flip" column is by reading the code.

| # | n | Cause | Action | Expected to flip |
|---|---|-------|--------|------------------|
| A | 27 | `tests/history.rs` index/null panics (serde_json `index.rs`) | belongs to sw7-shape | none here |
| B | 8 | A native feature is projected as a row with only its own kind (`ops.rs`: "the source states only its own kind"); the mapper stops with that text. Tests still expected "native is not mapped yet", a canvas that continues, and the removed `f3d:history-tail` sentinel text | expectations changed in `history/mod.rs`: the design layer states a native row without its kind, so canvas, flat pattern and tail sentinel can no longer be told apart and stop like any native | 8 (components inserted, copies, first unmapped, canvases, tail, flat patterns x2, other kinds) |
| C | 9 | Product gap: `design_history/sweep.rs` could not project a path of input edges ("selection is not supported yet"); the fixture adapter also turned `historical_edges` paths into a native sweep. `sweep.rs` in the mapper reads `historical_edges` | `Selections::input_edges` in core `sweep.rs` (whole named edges of the sweep's own input state, same checks as blend edges); adapter `pick` maps `historical_edges` to named edge picks | up to 9 (topological_edges.rs); the Import-vs-Partial one also needs F/E |
| D | 3 | Fixture scope row lacked `active_arrangements`, `occurrences`, `current`, `unproduced` | row completed in `legacy.rs` sibling-edit test | 3 |
| E | 8 | FreeCAD writer tests (`dutchman-freecad/src/tests.rs`): a native row after a kept prefix gives mode Import instead of PartialHistory; `to_value` rows edited then re-read. Cause not proven; the stop with a native after sketch+pad should still keep the prefix | one expectation changed (the stop is named at the sketch that the failed solid carries). The rest left: needs a run to see which feature the mapper blocks | 1 |
| F | 5 | Core `design_history` fixtures: bare `tree_node` is not `codec:name` (wire refuses); sheet `rule` is a string reference, test gave a map; wall without a profile fails before the rule; a lone root group is projected on purpose (sketch-only designs), the test claimed otherwise | tests changed to the real shapes; lone group case replaced by two root groups without a timeline | 5 |
| G | 5 | Real FreeCAD files: a coordinate system is a `datum_frame` row, not `datum_coordinate_system`; a datum point used by a frame was refused by `helpers.rs` | `helpers.rs` accepts `datum_frame` as a user that embeds its placement; test looks for `datum_frame` (no "nothing uses it" note, a frame builds nothing) | 2 (F18b, F18c); binder tests (3) not resolved |
| H | 15 | Core assembly unit tests. Nested joint paths: `joints.rs` refuses a path of more than one occurrence ("nested joint connector frame composition is not supported yet") and the fixture adapter writes one-step paths. Repeated sketch slicing tests edit `model.features` rows that no longer round-trip | not changed: supporting nested paths needs the frame space of the deepest step decided (the consumer rebases frames from the outer occurrence) | none |
| I | 4 | Solidcraft assembly integration: `body_names` / appearance expectations | not analysed | none |
| J | 12 | Real files through CLI/MCP/preflight/sketch golden: history counts 0 for FreeCAD/f3d inputs | not analysed; likely the same projection result as G/E | none |

Not touched: `ops.rs` blend code, `edge_picks.rs`, the solidcraft blend/Context module.
Open: E, H, I, J need one run each to read the real reason.
