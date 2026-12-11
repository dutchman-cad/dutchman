# Blend refusal investigation

Round 2 reproduced both refusals with released Dutchman 0.5.2 and an
explicit SolidCraft 0.61.0 executable. Fault attribution remains incomplete.
No native bytes were decoded outside cadmpeg. No private design data, names,
dimensions, coordinates or geometry are included here.

All private reports, cuts, replays and logs are under `.lane/private/`, whose
mode is 700. These artifacts must remain private and must not be published.
The released executables were run with nice 10, one conversion at a time.
No build or cargo command was run.

## File 1 (chamfer)

- Whose bug: undetermined; the refusal was reproduced, but source edge, size,
  side and units have not been compared with the emitted blend.
- Structural evidence: the refusal describes overlapping blend bands on a
  shared face. The operation has multiple distance groups. The helper finds
  the refusal but does not locate its part: the part summary says history
  stopped at a feature rather than containing the refusal prefix its part
  filter expects. A direct part cut reaches the chamfer.
- With verification disabled, the writer omits the chamfer because its edge
  lookup needs replayed history. With verification enabled, the cut report
  reproduces the refusal, but the emitted replay contains only timeline and
  inspection commands, with no refused chamfer command. Thus neither cut is
  a standalone reproduction of the refused operation.
- Repro path: none validated; private evidence is in `.lane/private/file1/`.

## File 2 (fillet)

- Whose bug: undetermined. Size and units have partial supporting evidence;
  source edge identity and side remain unverified.
- Structural evidence: the refusal describes overlapping blend bands on a
  shared face. A verified cut retains a refused fillet command. Its emitted
  radius is a literal with explicit millimetre units and matches a decoded
  millimetre length parameter owned by the source fillet in `contents` output.
  This comparison does not establish that the selected edges match the
  source's decoded topology, or fully prove the dimension law.
- Replaying that verified cut on SolidCraft 0.61.0 exits 1. The helper's
  unverified cuts replay with exit 0 but omit the refused operation; those
  exits must not be counted as successful blend rebuilds.
- Repro path: none synthetic or public; private evidence is in
  `.lane/private/file2/verified.sc` and its adjacent replay and report.

## Checks and outstanding work

- Confirmed the specified released converter and both inputs are accessible.
- Ran `cut.py --private --report` separately for both inputs with SolidCraft
  0.61.0 selected. Both helper runs exited 0, with the limitations above.
- Ran direct verified cuts for both blends; both conversion processes exited
  0 while their reports recorded the refused blends.
- Ran a direct unverified chamfer cut and replay: replay exited 0, but the
  operation was absent. An initial cut used the wrong part and returned a
  feature-range error; the subsequent cut used the correct part.
- Ran the verified fillet replay: exit 1.
- Ran `contents --json` on both inputs and compared the fillet's emitted
  radius with its decoded owned length parameters without publishing values.
- No fresh 0.60.2 run, synthetic regression test, or synthetic repro was made.

The remaining attribution requires cadmpeg's full decoded blend groups and
edge references, including their relationship to the replayed geometry.
The inspected `contents` interface exports parameter values and feature
summaries, but not those operation/topology records. In addition, the verified
chamfer cut does not retain its refused command. Without that evidence,
changing the writer or asserting a SolidCraft limitation would be speculative.
No production code was changed.

The requested public destination is outside the lane's permitted write
locations; the first rule permits output only inside this worktree and the
build spool. No attempt was made to write there. Even with access to that
destination, no synthetic artifact is ready for publication: attribution and
a structurally justified synthetic reproduction are still outstanding.
