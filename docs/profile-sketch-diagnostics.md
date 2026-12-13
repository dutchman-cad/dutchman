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
design state/placement evidence before relaxing the corresponding guard. Run the
probes with CI-built binaries or on a build host to identify the evidence retained
for each native profile pick.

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

Synthetic checks:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s lanejob -p 'test_profile_probe.py' -v
```

Rust regressions cover encoded entity and sketch
identities, collisions, preserved native suffixes, a complete sketch outside history,
cross-component ordering, and refusal of an unresolved outside-history sketch.

## Native profile picks

A native target is not a missing sketch ID. The probe now reports every native pick's
native-value kind, container type and size, resolved identity kinds and count, witness
fields and tagged kinds, candidate sketch count, and how many candidates precede the
consumer. It also counts resolved faces in the consumer's stored input state. Native
payloads are inspected only as already decoded JSON structures: no bytes or opaque
strings are decoded by the probe, and no identifiers, native values or coordinates
are printed.

A native pick with an explicit resolved `sketch_region`, `sketch_entity`, or whole
`sketch` identity uses the same carrier and input-ordering checks as a named pick.
A region retains its stated outer boundary, holes, trims and directions. Several
resolved boundary curves must belong to one earlier sketch. More than one region
identity for a single native pick is ambiguous and stays refused. Native picks with
no such neutral evidence no longer fall through to a misleading missing-sketch
message; they explain that a resolved region, boundary identity or input face is
not supported yet. Names and native payload strings never establish a match.

For resolved faces, the input-face resolver from the native-body binding work
checks the consumer's unique stored evaluation (or a unique surface witness there).
The resulting `historical_faces` operand uses main's existing face-profile path:
`history/extrude.rs` and `history/revolve.rs` call `face_profile::map`, which rebuilds
closed planar boundaries from input edge geometry and requires the existing replay
proof. A model edge, body or vertex gets a refusal naming that resolved kind. A
face without usable input geometry or a unique replay match remains refused by
that same path; a face is never substituted with an unrelated sketch.

Main's legacy sketch profile path already had a sketch ID in the decoded model
operand (`sketch_selection` carries that sketch and native sub-picks). Its native
region handling in `history/profile.rs` can use that known carrier and existing
bounded replay/region proof; it does not turn an arbitrary native target into a
design sketch ID. The design-only path therefore needs neutral resolution from the
reader rather than the earlier ID-normalization fallback. Legacy snapshots now
also report the actual legacy profile kind and native-subpick count when the
feature matches by explicit identity. No match or absent snapshot is reported
explicitly, without matching feature names or assuming equal arena order.

The raw example output contains decoded design and topology records and is intended
only for the pipe into the counting probe. Save raw comparison snapshots only under
`.lane/`. Public-file improvement still needs a build-host rerun; absent resolved
identities or witnesses require reader support rather than profile guessing.

## Planar input faces and unnamed sketches

A decoded native sketch tag without an identity now reports: “its profile names a
sketch without saying which one; this is not supported yet”. The reader must supply
that identity; normalization cannot recover it.

Native selections with the explicit `kind: profile` purpose tag retain the same
input-state and identity proof as untagged selections. That purpose tag is removed
only when passing the proven profile selection to the generic input-face resolver.
The historical-face writer emits one sketch from every outer and inner boundary
loop, using the stored input edge geometry, and retains the feature's replay proof.
Explicit non-planar input surfaces remain refused even when their rim happens to
lie in a plane. Missing or open boundary loops remain named refusals.

Probe output now includes the actual projected operation status and a fixed refusal
category. `first_profile_diagnostic` selects a refused profile feature, and
`first_blocked` identifies the first native projection row in timeline order.
An opaque source pick can belong to a mapped feature; its source target kind alone
must not be counted as a blocker. These are projection results; writer replay can
still refuse geometry it cannot prove.
