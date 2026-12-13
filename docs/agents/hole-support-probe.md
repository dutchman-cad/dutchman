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

Input-state membership prefers a current design evaluation explicitly before the
hole at its feature ordinal. It materializes the base evaluation chain and face
deltas; missing bases, ambiguous evaluations or unhandled removals yield unknown.
`support_in_design_evaluation_at_hole_ordinal` reports this separately.
The legacy fallback requires an input state for the hole and resolves its
`input_of` feature to the hole's timeline ordinal before checking the selected face
in that state's face list. It never infers membership from the face's body owner.
Without such a state, membership is `null`, rather than a guessed `false`.
`input_ordinal_evidence` states the evidence used; it does not claim that the legacy
input topology supplies an independent evaluation timestamp.

`axis_relation` is `radial`, `parallel`, `skew`, or `unknown`. `radial` requires both
perpendicular axes and the same cylinder-axis crossing tolerance the writer uses.
`skew` includes non-radial perpendicular axes. Missing cylinder geometry or a
spatial placement gives `unknown` and a null surface-distance fraction. An unsigned
axis uses its origin for that distance; a directed placement uses its entry point.

## Every requirement of the saved-support proof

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

## Interpretation of the unchanged stop

The exact generic curved-face refusal occurs only after the saved-round proof
returns no match. Failures of radial placement, height or inward direction have
other messages. Therefore the unchanged generic stop does not justify relaxing
an axis tolerance. The most plausible restriction is requiring the immediately
preceding solid to be a supported new-body builder: a hole following another cut,
blend or hole cannot satisfy it even if an older operation created its carrier.
A missing/reversed saved support is another possibility. These are hypotheses;
`writer_failed_checks` from the member run is needed to distinguish them.

No acceptance checks or tolerances change in this diagnostic revision. Rust tests
assert named failures for an unmapped preceding builder; Python tests cover input
ordinal matching, anonymization, axis classification and normalized distance.
