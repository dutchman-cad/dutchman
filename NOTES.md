# SolidWorks shape investigation

Letters follow the six cases in the task brief, in order. No private names,
coordinates, dimensions, or native payloads are included here.

## Evidence and limits

Inspected the existing decoded CADIR, conversion losses, written container feature
kinds, and SolidCraft evaluations of both outputs. All six containers contain one
STEP import and only reference sketches thereafter (D has no sketches). None
contains a rebuilt solid operation. Therefore these discrepancies are not a
history rebuild passing verification. Flattening is recorded in every report.

The available CADIR has topology, not independently measured decoded-body volumes.
SolidCraft's output measures the STEP bridge, not CADIR directly. Comparing it to
supplier STEP cannot distinguish a decoder error from a cadmpeg STEP encoder error
without a separate CADIR measurement. No exact volume attribution is claimed below.
The release results also predate the separate multi-shell refusal in #1622.

## A

Decoded: 11 bodies, 26 shells, 906 faces; one region has 16 shells.
Written evaluation: 11 bodies, 894 faces; one body has 16 kernel shells.
Supplier STEP evaluation: 11 bodies, 816 faces, one shell per body.
Body count is preserved. Losses explicitly name omitted unclassified faces and
solid regions reduced to sheets. cadmpeg handoff: inspect `geometry.regions[].shells`
and `geometry.shells[].members`, including face surface bindings rejected by the
STEP writer. Extra shell membership is present before Dutchman writes. The exact
volume deficit remains unlocalized between decode and STEP encoding.

## B

Decoded: two bodies, 19 shells, 999 faces; one region has 18 shells.
Written evaluation: two bodies but only seven measured faces; one body's kernel
shell count is unavailable. Supplier STEP: two bodies, 897 faces, one shell each.
No body was dropped by Dutchman. Severe face loss occurs between decoded CADIR
and the evaluated import. cadmpeg handoff: audit the multi-shell region's
`shells` and shell `members`, and the STEP representation of those shells. Existing
history flattening names an unresolved pattern, which does not explain this shape
loss. The multi-shell refusal is needed; a positive volume alone is insufficient.

## C

Decoded: six bodies, 21 shells, 217 faces; one region has 16 shells.
Written evaluation: six bodies, 123 faces, including one 16-shell body.
Supplier STEP: six bodies, 127 faces, one shell each.
Losses name omitted unclassified faces and a solid region reduced to a sheet.
cadmpeg handoff: audit region shell membership and unresolved face surfaces in
`geometry.faces`/`geometry.surfaces`; body count is preserved. The precise volume
cause still needs independent decoded-body measurement.

## D

Decoded: 25 bodies, 42 shells, 1240 faces; one region has 18 shells.
Written evaluation: 25 bodies, 1236 faces. Supplier STEP: 25 bodies, 1280 faces.
Both evaluations contain an 18-shell body. No rebuilt operations exist.
Losses name omitted unclassified faces and a solid region reduced to a sheet.
Multi-shell presence alone does not explain the area excess because the supplier
also has it. cadmpeg handoff: compare face surface parameterization, trimming,
orientation, and shell membership across the STEP bridge. Exact cause unresolved.

## E

Decoded: three bodies, 20 shells, 510 faces; one region has 18 shells.
Written evaluation: three bodies, 503 faces. Supplier STEP: three bodies, 509 faces.
Both evaluations include an 18-shell body. Body count is preserved; exact volume
agreement does not establish surface agreement. Losses explicitly name four
unsupported-surface faces omitted from a shell and reduction to a sheet.
cadmpeg handoff: inspect omitted face surface bindings, trim/orientation and
shell membership. Doubled faces are a hypothesis, not established by these counts.

## F

Decoded: one body, one region with 21 shells, 369 faces.
Written evaluation: one body, 249 faces, 21 kernel shells.
Supplier STEP: seven bodies, 835 faces, one shell each.
The body-count discrepancy already exists in CADIR; Dutchman did not merge seven
decoded bodies. cadmpeg handoff: inspect body/region ownership construction and
`geometry.regions[].shells`. Saved declared area and volume exist in
`model.declared_measures` but are omitted by STEP export; their omission is reported.
A same-import replay cannot establish agreement with the original source.

## Verification change and remaining work

Import verification now reports a body-count mismatch even when every measured
body has positive volume, and reports non-finite volumes. Synthetic tests cover
extra/missing bodies, an unknown source count, and non-finite measurements. This
closes a general verification gap; it does not repair these six source geometries.

Still required: independent decoded-body volume/area measurement and cadmpeg-side
record attribution for A–E, plus the existing multi-shell refusal (#1622). A–E's
exact numeric discrepancy cannot honestly be assigned to a specific native field
from the saved reports alone. No private geometry is included in tests.

Validation: formatting, changelog validation, and whitespace checks pass. The
requested targeted `dutchman-solidcraft` unit test was refused by buildq's
public-code CI policy, before compilation. Rust tests and broader CI remain pending.
