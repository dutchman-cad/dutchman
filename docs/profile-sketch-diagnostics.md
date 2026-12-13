# Profile sketch diagnostics

Reading an unresolved profile sketch reference is not supported yet. Dutchman keeps
final geometry when it cannot map that history. Sketch references now use the same
unique member identity fallback as entity references. Both also compare one percent-encoding
layer (including `%3A` versus `:`); ambiguous matches stay refused. Exact identities
win. Occurrence paths and native key suffixes are preserved, never stripped or
matched by display name. Repeated encoding is not decoded recursively.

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
carrier. A sketch with resolved placement and complete readable entities, but no
history carrier, is now carried once immediately before its first profile consumer.
Unresolved placement or unsolved entities keep the refusal. Existing timeline
carriers retain their input-state ordering check; a later-owned sketch does not
establish input-state availability.

Construction curves, points, and solved defined geometry already have projection
paths. A later edit, a component transform, or an unresolved linked curve needs explicit
design state/placement evidence before relaxing the corresponding guard. This lane
has not measured the public-file cohort; run the probes with CI-built binaries or on
a build host to determine which remaining references need reader support.

The probe reports target kind separately from missing geometry: an unsupported
pick kind must not be interpreted as proof that the referenced sketch is absent.
Reference forms expose only fixed codec/arena enums and encoding/path flags. Exact,
percent-normalized, and unique member matches are counted separately. Matching row
locations are searched throughout the decoded design (including rows nested outside
the top-level sketch list). A normalized match does not authorize stripping an
occurrence path or substituting a different component's placement.

Main's legacy path calls cadmpeg's decoder in `decode.rs`, then its
`design_history::project` returns immediately when `ir.model.features` is nonempty.
The old SolidCraft profile path consumes the decoded model sketch identity directly;
it does not resolve that profile through the design sketch list. Therefore a
successful main conversion is not evidence of design-list membership.

To compare actual legacy records, save a main-built inventory JSON from the same
file under `.lane/legacy/<input basename>.json`, using main's read API and serialized
CADIR, then set `PROFILE_LEGACY_DIR="$PWD/.lane/legacy"` when running the scripts.
Alternatively pipe the example into the Python probe with `PROFILE_LEGACY_JSON`
pointing to that one snapshot. The output reports legacy match mode, ambiguity count,
and entity count without exposing identities. Without a snapshot, it explicitly
reports `legacy_available: false`; it does not infer main's result. This comparison
needs a main build and cannot be performed by the design-only binary alone.

Synthetic checks: `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s lanejob
-p 'test_profile_probe.py' -v`. Rust regressions cover encoded entity and sketch
identities, collisions, preserved native suffixes, a complete sketch outside history,
cross-component ordering, and refusal of an unresolved outside-history sketch.
