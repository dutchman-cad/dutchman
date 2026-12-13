# Design history readers

The design-layer projection reads extrusions, revolutions, holes, patterns,
body transforms, splits, lofts, and helical sweeps through the current projection
modules. Evaluated input states supply topology rather than final-body guesses.
Unsupported operands retain their existing refusal and final-geometry fallback.

The core's `design_history::hidden::snapshot` and
`design_history::retention::snapshot` helpers read visibility and dependency
closure for one scope from an already decoded document. These helpers are not
called by conversion and do not change default output. They return a complete
scope or decline with a reason; they never return a successful prefix or use
legacy model history as a fallback. Geometry is serialized only for these explicit
snapshot calls, not for ordinary history reads.

Visibility declines configured scopes and native FreeCAD container visibility.
Retention declines configured scopes, missing roots, missing seeds, ambiguous identities,
and over-budget dependencies. Both retain the bounds and refusal checks from the
original design-reader adapters.

Design sketch selections that identify carrier fragments by index and count still
need resolution into ordered boundaries with parameter ranges and traversal
directions. The current projection does not resolve those references; affected
history may stop at a crossed-profile refusal. Whole-carrier loops cannot safely
substitute for trimmed region boundaries.

Parameter ordinals in the model-history JSON view restart for each owner.
Two sketches can each own a dimension at ordinal zero; dimensions of the same
owner retain their relative order.

Region projection regressions build synthetic typed design sketches and selections
in code. Whole-region picks reference directed loops in the projected sketch;
tests resolve those loop references to check selected edges, holes, and shared-edge
traversal. Compressed native query decoding remains in cadmpeg.

The design reader retains source members as embedded assets. Equivalent geometry
and history can therefore have different retained source bytes, for example when
a bundle uses another accepted schema spelling or adds optional sketch information.
Regression comparisons verify those expected source differences explicitly and
require all remaining document fields to agree.

Parameter-binding regressions build typed design parameters with resolved quantity
caches and explicit expression-reference tokens. They check the consumer's projected
extent, parameter ownership, retained expression and dependency identities, and
`bound_parameter` source property. Source expression evaluation belongs to cadmpeg.

A datum that cannot be projected still retains its references to other feature
records. Its picked helpers remain dependencies of the refused feature; they
must not be reported as unused merely because its placement is unresolved.

Resolved planar sketches retain their source-plane construction references as
helper dependencies. A solved frame alone does not imply that a binder is unused;
its source geometry must still satisfy the writer's existing helper checks.

When an Onshape Derived insert arrives only as a native operation, the projection
cannot supply a referenced design or publish its companion. Its refusal names that
missing reference and keeps the final geometry. Exporting the referenced Part Studio
as STEP and converting it separately is a workaround; it does not make the insert
editable.

A linked plane datum uses its resolved plane or an earlier resolved source datum.
A captured plane witness is used only with a current preceding evaluation. Its link
remains a dependency; broken links and unresolved placements still stop history.
