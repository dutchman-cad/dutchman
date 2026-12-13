# Profile sketch diagnostics

Reading an unresolved profile sketch reference is not supported yet. Dutchman keeps
final geometry when it cannot map that history. Sketch references now use the same
unique member identity fallback as entity references; ambiguous members stay refused.

On a build host, `lanejob/probe.sh file.f3d ...` builds the small `profile_probe`
example and prints profile reference conditions, curve kinds and counts, and history
ordinals. `lanejob/m.sh` prints design projection totals and the first profile diagnostic.
These are design projection diagnostics, not SolidCraft replay results. No native
identities, constraints, coordinates, or names are printed in diagnostic records.

The exact former “profile sketch is malformed” verdict had four sites:

- Design `ops::profile`: first named target is neither a readable sketch nor region
  reference nor an entity resolving to a sketch (including missing entity records).
- SolidCraft whole-sketch profile: the tagged sketch payload is not a string.
- SolidCraft open-chain profile: the sketch-entities payload has no sketch string.
- SolidCraft contour flange: the sketch-entities payload has no sketch string.

The related outside-history refusals occur when the selected sketch has no planned
carrier. Owners outside the flattened timeline and stored-body owners do not get
synthetic sketch carriers. Input-state profiles also require a carrier preceding the
consumer; a later-owned sketch does not establish input-state availability.

Construction curves, points, and solved defined geometry already have projection
paths. A later edit, a component transform, or an unresolved linked curve needs explicit
design state/placement evidence before relaxing the corresponding guard. This lane
has not measured the public-file cohort; run the probes with CI-built binaries or on
a build host to determine which remaining references need reader support.
