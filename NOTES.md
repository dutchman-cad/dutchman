# Switch round 6: None and missing-view failures

## Input-topology view cluster

Cause: `design_history::project` computed bounded `Plan::input_topologies` for selection
resolution, but `Rows::finish` omitted that arena. Tests editing the projected model then
indexed JSON null. The projection now includes those existing rows without additional
sampling or changes to the sampling limits. A regression assertion checks the projected
arena and its document round trip in the existing synthetic state test.

Expected to clear the missing-arena panic for the assigned historical-curved-end,
closed-blend, measured-inference and split tests that edit `feature_input_topologies`.
Their eventual conversion assertions still need CI verification; an arena fix alone
does not establish those assertions pass.

## Parameter-owner scope cluster

Cause: the shared legacy fixture adapter splits product-owned features into separate
design scopes but previously put every parameter in the default scope. Complete parameter
reads refuse an owner outside that scope, leaving the parameter view empty. Parameters
now follow their owner through the generated container and scope membership. Ownerless
parameters retain the default scope. Added a synthetic regression for a child-owned parameter.

Expected to clear the empty-parameter indexing in `cube_with_height_parameter` and
`cube_with_bound_distance_parameter`, including the assigned native symmetric extrude,
parameter-following, unmatched parameter and Inventor bound-distance tests.

## Unresolved clusters

Stored-body view mutations (`model.history_bodies`), missing sketch/loft/sweep/curve
projection, assembly sketch metadata and joint limits, the native decoded Fusion sketch,
FreeCAD helper expectations, CLI narrowing, and the timeline root-group expectation remain
unresolved. No passing result is claimed for these assigned cases. The full assigned set
has not been completed.

## Validation

`git diff --check`: passed. Changelog validation passed after correcting its heading. No cargo commands or builds were run, as required by the
brief. `rustfmt` was not found on PATH. Both new regression checks and all assigned
conversion tests still need CI. No buildq job is running.
