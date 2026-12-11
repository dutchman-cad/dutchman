# Unbound Onshape parts

## Cause investigation

The reported regression is be9830fd versus 3f6081dc: X05a goes from four
history rows to zero despite a populated design arena. Unmatched part names
must not imply absent history.

At this lane's base (92783371), design_history::project already iterates
Plan.order.members, not final bodies. states::final_outputs only decorates
those rows with outputs. Rows::finish returns None only when no feature rows
were built. The SolidCraft map_into entry checks design_only_history and then
reads ir_wire's projected model.features, sorted by ordinal. No protected file
was edited.

The pre-switch onshape/mod.rs part_bodies path reports
onshape/history.part-not-matched, leaves ambiguous bodies unbound, and continues
the feature loop. The current projection likewise does not require output
bindings. Thus the proposed final-bodies-first cause is not established in this
checkout. Assembly slicing does seed features from ownership or outputs; that
is another place to inspect with the actual failing conversion, rather than
assigning one component's history to all components speculatively.

## Change

Keep timeline selection and output bindings intact; report the newly named
loss design-history/parts-unbound when final geometry lacks producer bindings.
Add a synthetic sketch plus two extrusions with unbound final geometry and
assert all three rows survive in timeline order with the loss. Extend the
bound-state test to check the output binding and absence of this loss.

## Acceptance and remaining verification

X05a should retain its four pre-switch history rows, with a named note for
its two unbound parts. X01a should retain its existing timeline rows and any
resolved output bindings; missing bindings should add a note, never remove rows.
Neither file was supplied in this worktree, and no conversion was run. This
change adds explicit diagnostics and regression coverage; restoration of the
reported real-file regression remains unverified and its exact cause unresolved.

cargo fmt passed. Cargo tests were not run, as required by the lane's no-cargo
rule. CI should run dutchman-core's unbound_final_parts_keep_the_timeline_and_name_the_loss
and final_outputs_bind_only_bodies_first_appearing_after_the_feature tests.
