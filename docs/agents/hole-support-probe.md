# Diagnose a saved cylindrical hole support

Run `bash lanejob/probe.sh <input>` on the build machine. This lane runner builds
the converter and the `dutchman-core` example `hole-support-probe`, converts the
supplied input, and prints one JSON object per hole refused with
`a hole referring to a curved face is not mapped yet`. It does not embed input
paths. Logs, the conversion report and generated design stay under `.lane/probe/`;
these can contain private information and must not be published.

The example uses the ordinary core reader (native decoding stays in cadmpeg).
Decoded IR goes to the anonymizer through a pipe. Its output contains only fixed
enums, booleans, check names, and the dimensionless distance from the placement
point to the support cylinder divided by radius. No identifiers, names, coordinates,
absolute dimensions or ordinals are printed in the final structure output.

The runner opts into an internal diagnostic with `DUTCHMAN_HOLE_SUPPORT_PROBE=1`.
At the precise saved curved-face refusal the writer emits the first failed check
from `saved_round_checked`, using its actual mapped sketches and feature names.
The example joins these records to refused holes internally by ordinal and prints
only the check names in `writer_failed_checks`. Retries may produce multiple
checks, which are deduplicated. `raw_structure_first_failed_check` is supplemental:
it does not establish mapping success or reproduce profile normalization.

Input-state membership selects the latest eligible evaluation before the hole's
input boundary, even when that evaluation belongs to a feature several steps
earlier. It uses `design_history::input_evaluation::face` in both the writer and
reader example. State composition reuses main's bounded stored-state resolver
used by blend and dress-up readers. Selection follows #1583's latest-before rule;
#1583's `StateIndex` itself is not present on main at this pin.

`support_containing_evaluations` lists every resolved containing evaluation in
the active scope/configuration, with relative position `before`, `own` (the hole's
result), or `after`. `evaluation_lookup_trace` also includes noncontaining and
unresolved evaluations and marks which one supplies input. These lists expose no
IDs or absolute ordinals. `writer_input_lookup` names the lookup used. Delta/base
chains are composed, including removals; the lookup never searches past a later
noncontaining input just to find an older matching face. Stale, ambiguous or
unresolved states do not prove membership. Unknown container boundaries remain
unresolved rather than inventing an order.

When no prior design evaluation is available, the existing legacy hole input
checkpoint remains a fallback. Its `input_of` feature must resolve to the hole's
ordinal; body ownership is not evidence. A support whose first resolved occurrence
is the hole's own result or a later evaluation is refused with
`the support face first appears after this hole`. The runner includes that refusal
as well as the original generic curved-face refusal.

`axis_relation` is `radial`, `parallel`, `skew`, or `unknown`. `radial` requires both
perpendicular axes and the same cylinder-axis crossing tolerance the writer uses.
`skew` includes non-radial perpendicular axes. Missing cylinder geometry or a
spatial placement gives `unknown` and a null surface-distance fraction. An unsigned
axis uses its origin for that distance; a directed placement uses its entry point.

## Saved-input cylinder proof

The saved surface now supplies the carrier directly when exactly one saved,
forward cylinder face belongs to the latest resolved input evaluation before the
hole, or to its unique legacy input checkpoint when no prior evaluation exists.
The input boundary comes from timeline order, with explicit legacy ordinals used
only when the design timeline is absent. Body ownership is insufficient.
The surface must give a finite origin, finite positive radius and nonzero axis.
This path requires SolidCraft 0.62 or newer and does not reconstruct the preceding
builder or derive a finite height from it. The directed placement must be on the
surface, radial within the existing tolerances and inward. An unsigned placement
must have its origin on the surface as well as satisfy the existing unique radial
entry rule. Off-surface and off-radial placements remain refused.

## Fallback builder proof requirements

The following requirements apply when the saved face lacks input membership.
The historical-input-face path also remains unchanged.

The common checks require:

- A `faces` or `resolved` selection containing exactly one string face ID, resolving
  to a saved face with explicit forward sense and a solved cylinder surface.
- A finite origin and radius and a nonzero normalizable cylinder axis. Radius must
  be positive in the builder branch.
- A preceding non-sketch feature with ordinal strictly below the hole's ordinal.
  The latest such feature must be present in the writer's mapped feature names;
  an intervening unmapped operation cannot be skipped.
- That preceding operation must be a new-body cylinder primitive or extrusion.

The primitive branch additionally requires:

- Cylinder solid, full turn within `1e-9`, positive radius matching within `1e-6`
  mm, and positive finite height.
- A finite placement with three unit axes within `1e-9`, mutually orthogonal
  within `1e-9`, and a translation.
- Builder and support axes parallel within `1e-9` in absolute dot product and
  coaxial within `1e-6` mm. The builder establishes the finite axial interval.

The extrusion branch additionally requires:

- One-sided blind positive finite length, no stated nonzero numeric draft, and
  absent start or a profile-plane start.
- Absent/profile-normal direction or reversed-profile-normal direction.
- A resolvable profile whose normalized selection is `all`, and a mapped sketch.
- Exactly one profile loop with exactly one entity use, naming a mapped circle.
- Sketch normal parallel to the support axis within `1e-9` in absolute dot product.
- Source entity belonging to that sketch, with circle geometry and finite radius
  matching within `1e-6` mm.
- A mapped circle center whose world position lies on the support axis within
  `1e-6` mm. Its sketch plane and signed extrusion length establish the axial interval.

Once a support is proven, placement must also pass the existing rules:

- A finite directed entry lies on the cylinder within `1e-6 * max(radius, 1)` mm
  and within the builder height interval (allowance `1e-6` mm). Its unit direction
  has inward radial dot product below `-1e-9`; tangencies and outward entries fail.
- An unsigned axis is perpendicular to the cylinder axis within `1e-9` and crosses
  it within `1e-6 * max(radius, 1)` mm per cross-product component. The two radial
  intersections must differ in distance from its origin by more than that same
  tolerance, so the nearer entry is unambiguous. That entry must lie in the finite
  interval. The cylinder then supplies the inward direction.
- Multiple spatial placements must each be directed and pass the same single-entry
  checks, and must meet the existing common-plane, common-direction, count and
  version checks. Sketch-location holes retain their separate mapping rules.

## Interpretation of builder failures

A join/cut extrusion or a multi-curve region need not recreate an existing cylinder
from one filled circle. Such builder failures no longer block a radial hole when
the saved face has input membership at the hole ordinal. Without this membership,
the builder proof retains every earlier requirement. The probe's raw builder
checks are supplemental and can fail even when the new input-member path succeeds;
`writer_failed_checks` records actual writer proof failures only for refused holes.

Synthetic Rust tests cover a join extrusion of a non-circle region with a radial
hole, off-radial and off-surface refusals, tolerance, unsigned placement, ordinal,
face sense, selection multiplicity and older targets. Existing builder tests still
cover files lacking input membership. Python tests cover probe anonymization,
ordinal evidence, axis classification and dimensionless distance.
