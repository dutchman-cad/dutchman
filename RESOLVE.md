# Merge resolution

## crates/dutchman-core/src/design_history/mod.rs

The switch makes `ir.design` the only history source and returns temporary JSON
rows plus projection counts, without mutating the document. Main #1625 recognizes
deliberate no-history snapshots and carries their sketches alongside final bodies.

Keep the switch projection API and normal recipe projection. Recognize exactly
one unordered group containing only stored/sketch operations (no recipe features),
without reading `ir.model`. Run that path before the empty-design-feature guard,
so snapshot sketches survive even when there are no feature records. Return sketch,
entity and constraint rows with zero feature rows; retain the no-history message
and leave geometry untouched. Unsupported sketches still decline with a reason.

## crates/dutchman-core/src/design_history/tests.rs

The switch adds unordered recipe-group ordering and other projection coverage;
main adds a synthetic six-sketch snapshot regression and an ordered-timeline guard.
Keep all switch tests and append the main regression, inspecting returned rows
instead of removed model arenas. Also check document-view integration, zero feature
and refusal counts, unchanged geometry, and that an unordered recipe group is not
mistaken for deliberate no-history data. The main SolidCraft writer regression
remains in place.

## crates/dutchman-solidcraft/src/lib.rs

The switch tests whether an expected design-history projection actually declined.
Main excludes designs deliberately saved without history from that expectation.
Combine both: require design features, exclude deliberate snapshot groups, and
require projection to return None. No model-history arena is read.

## docs/guide.md

Already resolved on entry; retain the explanation of bodies and reference sketches
from Fusion designs saved without history.

## Validation

Conflict-marker scan and `git diff --check` pass. No cargo or compilation runs:
CI must compile and run the core projection and SolidCraft writer regressions.
Files are left unstaged; the merge index remains for the lead to resolve.
