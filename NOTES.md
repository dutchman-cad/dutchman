# Onshape design history investigation

## Cause at ba6b64ad

The brief describes the state at be9830fd, but acbadb86 (Read the Onshape Part
Studio history again) subsequently restored the in-tree REST history reader.
At this head, decode.rs returns early through onshape::read for Onshape bundles;
it never reaches the shared design_history::project report call. The reader
installs model-shaped rows in native/onshape. ir_wire::onshape_history exposes
those rows to the mappers. It does not populate design.features.

The thin-wall refusal in onshape/features.rs is reached by that legacy feature
mapping, not by design_history::ops. Its wording does not establish that the
bundle has been decoded into a design arena.

The onshape Cargo feature enables STEP, base64 and flate2, with no registry
Onshape codec feature. Cargo.lock contains no Onshape codec package. A safe
replacement needs the cadmpeg Onshape codec dependency and its supported entry
point established first; changing routing alone is insufficient. No new native
byte decoding was added to Dutchman. The existing path was left intact.

## Remaining implementation

Connect the cadmpeg Onshape decoder and its dependency pin, replace the legacy
bundle/history reader with that decoder, and use the common decode/projection
path. Verify actual decoded operation and sketch-carrier forms before adding
projection adapters. Remove native/onshape history fallback once that route is
working. Add synthetic decoder/projection regression coverage (sketch, extrude,
and another feature), update docs/onshape.md and add a History fragment for the
completed behavior. These changes have not been implemented by this lane.

## Acceptance checks still required

X05a should expose at least the four history rows reported on main, retain its
sketch with 24 entities and 20 constraints, and report design-layer projection
rather than the blanket onshape/history.not-supported loss. Its three design
features, one sketch, one scope and one container must survive the decoder seam.

X01a and X01b should retain at least their respective main-baseline history row
counts, preserve final geometry and placements, and name any feature-specific
projection refusal. Their counts and actual operation forms were not measured
in this lane; no private fixtures were read or copied.

## Validation

Read-only source and git-history inspection only. No cargo build or tests ran,
as required by the brief. No acceptance result is claimed. The code change,
synthetic tests, documentation update and changelog remain blocked on establishing
the cadmpeg decoder seam; this is an investigation-only draft.
