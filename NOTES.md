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
