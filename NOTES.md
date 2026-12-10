# SolidWorks curved-face investigation

Parts A–I follow the order of the private brief. No private geometry, dimensions,
names, native identifiers, or files are reproduced here. Evidence is from the saved
cadmpeg CADIR and fidelity reports and the saved SolidCraft containers, not a fresh decode.

## Findings and limits

Every saved design has an imported STEP body and reference sketches, with no rebuilt
solid features. The planes in the imported STEP already exist in CADIR
`geometry.surfaces[].geometry.value.kind = plane`. Consequently these saved imports
are not evidence of Dutchman sampling a revolve or helix, or STEP export tessellating
a decoded analytic surface. Recovering an analytic surface from the planes would be
speculation. The native record that introduced the planes remains unidentified.

The reader emits `sldprt/geometry.carrier-approximated` for approximate **curve**
carriers. This is already a reported loss, not proof of planar surface approximation.
The change makes that existing report explain the curved-boundary risk and next action,
while retaining the fit evidence, code, stage, and severity. It does not claim to fix
faceted surfaces. Surface recovery and a reliable surface-faceting diagnostic remain blocked
on identifying the native source records and their intended surfaces in cadmpeg.

## Per-part handoff

| Part | Saved decode versus saved STEP import | Reader evidence and remaining question |
| --- | --- | --- |
| A | Planes already decoded; STEP face count agrees with CADIR. | Intersection-chart, fitted surface-parameter, and inverse NURBS boundary carriers approximated. Identify native surface records behind the planes; expected curved representation is not established by these reports. |
| B | Planes already decoded; STEP face count agrees with CADIR. | Intersection-chart carriers approximated. A cylinder is still present in both saved representations; the brief's evaluated comparison needs reconciliation with body selection. |
| C | Planes already decoded; STEP face count agrees with CADIR. | Intersection-chart, fitted surface-parameter, and inverse NURBS boundary carriers approximated. Native analytic-versus-planar intent unresolved. |
| D | Planes already decoded; STEP face count agrees with CADIR. | Multiple bodies in saved decode. Intersection-chart, fitted surface-parameter, and inverse NURBS boundary carriers approximated. Reconcile selected evaluated body with the complete import before attributing missing surfaces. |
| E | Planes already decoded; STEP face count agrees with CADIR. | Intersection-chart and inverse NURBS boundary carriers approximated. Native analytic-versus-planar intent unresolved. |
| F | Planes already decoded; STEP face count agrees with CADIR. | Intersection-chart carriers approximated. Native analytic-versus-planar intent unresolved. |
| G | Planes already decoded; STEP face count agrees with CADIR. | Multiple curved surface types survive in the saved import. Intersection-chart and fitted surface-parameter carriers approximated. Evaluated body selection must be reconciled before claiming all those faces were lost. |
| H | Saved import retains cylindrical surfaces absent from the brief's evaluated comparison. | Pattern operations decode as unresolved family `pattern`; typed operands are incomplete. Reader also reports unavailable profile curves and unresolved body retention. No solid history is rebuilt. |
| I | Saved import retains cylindrical surfaces absent from the brief's evaluated comparison. | Pattern operation decodes as unresolved family `pattern`; typed operands are incomplete. Reader reports unavailable profile curves and an incomplete configuration snapshot. No solid history is rebuilt. |

For H and I the record/field to repair is
`design.features[].definition.operation`: decoded `kind = unresolved`,
`value.family = pattern`; expected a typed pattern with resolved seed, placement,
and repetition operands. Reader code `sldprt/feature.typed-operand-incomplete`
reports the gap. The evidence does not identify which operand binding first failed.
Dutchman cannot rebuild those operations from the unresolved family alone.
The saved imports retain geometry independently of rebuilding history; the evaluated
face deficit does not by itself establish that failure to rebuild caused missing geometry.

For A–G, inspect native provenance for `geometry.faces[].surface` and the referenced
`geometry.surfaces[]` records in cadmpeg. Expected versus decoded: the brief expects
curved faces while the saved decode already has planes. There is no native-record-level
proof yet that those planes are a decoder approximation rather than native stored geometry.
No native decoding was added to Dutchman.

## Validation

Synthetic report regression added in `dutchman-core`: preserve fit evidence and the
stable loss code while explaining shape risk and corrective action. Targeted execution
was refused by buildq because public-code tests must run in draft GitHub CI;
compilation and runtime results remain pending. Private fixture probes only read saved JSON and ZIP contents.
