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

# Switch round 7, part map: clusters of the 232 failing history.rs mapping/refusal tests

Grouped by script (`cluster.py` on `sw7-map.tsv`, first panic text). The "other" and
"history_line prefix" rows hide their cause in a loss text the panic does not quote, so
their counts are upper bounds for the clusters below them.

| tests | cluster |
|---|---|
| 90 | other |
| 50 | history_line prefix asserts (consequence of another refusal) |
| 18 | body naming: selected body not named by an earlier feature |
| 14 | sheet-metal ops the fixture adapter/design layer cannot express (attached plate, bend, hem, corner, edge flange on non-base) |
| 13 | historical profile not mapped (face extrude/revolve/loft) |
| 12 | native kind refused (own kind) |
| 9 | hole document value missing (hole not at features[3]) |
| 6 | historical face/cap proof fails before hole (earlier_cap) |
| 6 | pattern seed not available before the feature |
| 6 | feature order in document |
| 5 | stored base feature changed by later feature |
| 3 | parameter binding: literal instead of parameter name / parameter order |

## Root causes established by reading (no test could run: no cargo here, buildq refuses public code)

1. **Parameter binding (about 4 tests: `an_extrude_distance_follows_the_parameter_that_sets_it`,
   `an_inventor_extrude_distance_keeps_its_expression_...`, two `"10 mm"` vs `"d1"`).** The design
   projection names a bound dimension only as source property `bound_parameter` (parameter *names*,
   comma-joined, `design_history/mod.rs::Rows::row`). The mapper (`extrude.rs`, `Context::bound_parameter`)
   still reads `extent_distance_parameter` (a parameter *id*), which nothing produces any more, so the
   distance stays a literal. Fix belongs in the history Context module (owned by another session).
   Not edited here. Tests expected to flip once it reads `bound_parameter`: the 4 above.
2. **Sheet-metal attached plate / bend / hem / corner (about 14 tests, `"Plate"`, `"Sheet wall"`).**
   The fixture adapter (`tests/common/legacy*.rs`) converts only base flange, contour flange and edge
   flange. The other legacy kinds fall through to `native(kind)`, which the projection refuses with
   "the source states only its own kind"; `design_history/sheet.rs` states "bend ... not supported yet"
   and the design layer has no plate operation. These expectations cannot be made true by an adapter
   edit; they need a product decision (add a plate/bend mapping in the design layer, or retire the
   legacy-shaped expectations). No expectation was changed: the new value is not provably right.
3. **Hole cap proof (6 tests: `a_hole_to_an_earlier_cap_...`, `countersink_to_face_...`,
   `pointed_to_face_holes_...`, `holes_refuse_unproven_faces_...`).** `hole.rs::earlier_cap` returns
   `None` for the extrude that built the cap. Ruled out by reading: sketch `profiles` (the adapter's
   `legacy_sketches::translate` already writes `sketch_region` picks), feature ordinals, extent/start/op
   field shapes written by `ops.rs::extrude`. The failing condition needs one run with a debug print
   of the previous operation; do that in the first CI run.
4. **Hole document values `Null` (9 tests).** Same family: `document["features"][3]` is not the hole
   (the test reads `type` "extrude"), so the hole row is at another index or the document order
   differs. Linked to the ordering rows (`feature order in document`, 6 tests: sketches placed before
   their owner by `Ctx::owners`, which synthesises a sketch directly before the first feature that
   names it).
5. **Parameter order (`parts_keep_their_histories_inside_an_assembly`).** `parameters::complete`
   sorts by (owner rank, position, id), so a parameter owned by a later feature comes after one owned
   by an earlier feature; the fixture expects model-array order. The design order is the intended one;
   the expectation would change to `side, d1, Second_side, Second_d1` only after the owner of each
   fixture parameter is confirmed.

## Not done

No source edits and no expectation edits: every candidate fix is either in the off-limits Context
module (1), needs a product decision (2), or needs a failing run to pin the cause (3 to 5). First
action next round: one CI run with a `eprintln!` of the previous operation in `earlier_cap`, and
`bound_parameter` read in `Context::bound_parameter`.
