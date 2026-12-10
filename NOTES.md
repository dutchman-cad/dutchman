# SolidWorks shell and volume investigation

Cases A–F follow the order of the six inputs in the task brief. No supplier
identifiers, names, dimensions, or geometry are included here.

## A — body count: cause located; upstream shell-role handoff

The decoded CADIR has one solid body, one region, and 21 shells. Face.shell
assigns 186 faces to the main shell and six faces to each of 20 other shells.
The flattened import evaluates as 21 bodies, including an open body. This is
not a history pattern join/new-body mapping error: history was flattened.
STEP export omits 60 unsupported-surface faces and reports
`step/topology.region-solid-reduced-to-sheet`. The measured total volume is zero.

## B — body count: cause located; upstream shell-role handoff

One decoded solid body, one region, 19 shells: 189 faces in the main shell and
six in each of 18 other shells. Flattened output has 19 bodies and an open
body. STEP export omits 39 unsupported-surface faces and reports the same
solid-to-sheet reduction as A. The measured total volume is zero.

## C — body count: cause located; upstream shell-role handoff

One decoded solid body, one region, 15 shells: 129 faces in the main shell and
six in each of 14 other shells. Flattened output has 15 bodies and an open
body. Unlike A/B, there is no STEP solid-to-sheet loss in the saved report:
checking that loss alone would miss this case.

## D — volume disappears, rather than doubles

Both the supplier STEP measurement and flattened output contain two bodies.
Decoded geometry has two bodies, two regions, 20 shells: shells with 500 and
21 faces, plus 18 six-face shells. The output measurement explicitly reports
one open body skipped from volume totals. Only the other body's volume is
counted. No solid-to-sheet loss is present in the saved STEP export report.
The aggregate percentage therefore does not establish a doubled solid.

## Handoff for A–D

Inspect the active partition's shell/region records and their projection to
CADIR `geometry.regions[].shells`, `geometry.shells[].region`,
`geometry.faces[].shell`, and face sense. Shell.members is empty for every
shell in these four dumps; faces carry the shell links instead. Expected:
region boundaries, including void shells, must remain one solid region at
STEP import, rather than becoming independent bodies or an open shell.
Observed: the separate shells are exposed as bodies (A–C), or the main body's
volume is skipped (D). A/B additionally need the unsupported blend surface
carriers solved before STEP can close the outer shell.

The saved neutral dumps do not establish the native shell role field or its
expected numeric value. Native decoding belongs in cadmpeg; this handoff is
at the neutral topology/export boundary, not a claim that a particular native
field was misdecoded. The cadmpeg owner must distinguish reader shell-role
loss from STEP writer solid/void handling using the native records. No native
bytes were decoded in Dutchman for this investigation.

Dutchman mitigation: refuse SolidWorks solid regions with multiple shells,
before planning or writing the STEP fallback, with a named solid/void reason
and a source-STEP workaround. This covers all four cases without silently
unioning cavity shells or accepting a wrong shape. Synthetic test covers the
refusal through both planning and writing and permits sheet geometry.

## E and F — timeout stage remains unmeasured

Both saved cadmpeg dumps completed, so these inputs are readable. The supplied
artifacts contain no Dutchman progress log, stage timings, or process samples;
the summary records only the overall conversion timeout. That evidence cannot
distinguish Dutchman's cadmpeg decode from STEP planning/writing or downstream
import. In particular a separately successful cadmpeg dump does not time the
reader inside Dutchman. Exact stage attribution remains blocked on an
instrumented private-input run; no performance fix is claimed.

## Validation

- `cargo fmt --all --check`: passed after formatting the synthetic fixture.
- `git diff --check`: passed.
- Targeted synthetic regression requested through buildq; refused by its public
  code CI policy (draft GitHub CI must run it).
- Still required: compile and run the regression in CI, replay private inputs
  with the patched binary, native shell-role investigation in cadmpeg, and
  instrumented timeout runs for E/F.
