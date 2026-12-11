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

## Round 3

Attribution remains **blocked for both files**, not established as a SolidCraft
bug. No writer fix or public synthetic repro is claimed. Round 3 permits
synthetic output under `repro/blend-limits/`; destination access is no longer
a blocker.

### Source comparison

- File 1: source edge identity, adjacent faces, convexity, side/direction,
  and the two distances or distance/angle remain unavailable for comparison.
  The retained verified replay contains no chamfer command. Its successful
  replay is therefore not evidence that the refused chamfer works.
- File 2: the previous decoded length/radius agreement remains evidence only
  for size and units. Edge identity, adjacency, convexity and direction have
  not been established. A refused fillet command is retained in the replay.

The released `contents --help` offers summaries, not a decoded CADIR export.
The inspected implementation in `crates/dutchman-core/src/contents.rs`
exports bodies, parameters and suppression information, without the required
operation/topology records. No `cadmpeg` executable is on PATH, and the checked
release-directory location for it is absent. This does not prove there is no
other decoder installed. The repository has a CADIR serialization library,
but the inspected repro code uses it internally for subset trials rather than
writing the full decoded document. Building a decoder probe is prohibited by
this brief. Reading native bytes directly would violate the decoding rule.

The missing evidence is a private cadmpeg-decoded document containing blend
groups and their edge/face references, plus a trace of the refused chamfer's
actual emitted command. Until those are available, neither matching topology
nor a writer selection error can be asserted. A generic failing blend alone
would not settle attribution for these files.

### Round 3 checks

- Replayed each existing verified cut sequentially with nice 10 on both
  0.60.2 and 0.61.0: file 1 exited 0 on both, but omitted the chamfer;
  file 2 exited 1 on both with the retained fillet.
- Converted both complete inputs sequentially with released Dutchman 0.5.2,
  explicit SolidCraft 0.60.2 and target 0.52.0. Both converter processes
  exited 0. Both reports nevertheless record the requested blend as blocked
  by SolidCraft, describing size limits and overlapping blend bands.
- Private reports and replay logs are under `.lane/private/file1/` and
  `.lane/private/file2/`, with `round3-` prefixes. The parent private
  directory has mode 700. No private artifact was added to public repros.
- No cargo, build, native-byte decoding, production change or synthetic
  regression test was run or made. No public synthetic repro was validated.

Still required: the full source-to-emitted edge/face and parameter comparison
for each blend, followed by either a writer fix with a synthetic test or a
structurally justified synthetic refusal reproduced on 0.61.0. These are
blocked on the missing decoded records and chamfer command, not completed.

## Round 4

Two independent synthetic diagnostic repros are now retained under
`repro/blend-limits/fillet-shared-face/` and
`repro/blend-limits/chamfer-shared-face/`. Each contains a standalone
`replay.json`, a saved `pre-blend.sc`, and a structural description. These
reproduce the refusal class, **not a proved match to the private topology**.
All dimensions and geometry were chosen independently. Both use opposing
convex straight edges bounding one short planar face. SolidCraft 0.61.0
refuses both with the overlapping-band diagnostic and exit 1; separately
reducing each blend size makes the replay exit 0. The refused command stops
the CLI before saving, so the saved designs intentionally contain only the
pre-blend body. The replays contain the actual refused operation.

### Private cuts and inspection

`cut.py` is absent from this worktree and PATH; its location was requested.
No search outside the worktree was performed. Direct released Dutchman
0.5.2 conversions with `--no-verify --write-replay`, explicit target 0.61.0,
and `SOLIDCRAFT_CLI` pointing to 0.61.0 were attempted instead. Passing
`--solidcraft` together with `--no-verify` is rejected by this release.
Private artifacts remain under `.lane/private/` (mode 700).

The fillet cut at active feature 6 converts successfully but retains no
`solid.fillet`. The chamfer cut uses part 3, active feature 27 (source ordinal
28); it also converts successfully but retains no `solid.chamfer`. Replaying
the chamfer cut exits 0 and therefore does not confirm the requested refusal.
Earlier attempted part/feature combinations failed with explicit range or
assembly-container errors and were not counted as cuts.

Inspection of the earlier retained fillet replay, stopped immediately before
its blend and opened against its saved design, fails at `model.faces` with
“no body”. Face types, convexity and the limiting short face of the private
pre-blend body therefore remain unmeasured. The synthetic planar topology
must not be substituted for that missing evidence.

### Source selection comparison and remaining acceptance

The supplied structural findings establish agreement for all four emitted
fillet pick points with decoded source witnesses. They explicitly do not
establish the same geometric edge, adjacency, convexity, side, or pre-blend
body agreement. This narrows selection concerns without proving attribution.
For the chamfer, the emitted command is still absent from these cuts and no
source historical B-rep is available here. A source-to-emitted edge comparison
is **blocked**, not completed; no matching adjacency or convexity is claimed.

Acceptance remains incomplete: the exact requested helper cuts, private
refusal confirmation with retained commands, inspection of both pre-blend
bodies, proof that the synthetic topology matches each private case, and the
chamfer source-edge comparison still require the helper and decoded historical
records. No production code, cargo command, build or full test suite was run.

Additional replay check on 0.61.0: the new unverified fillet cut exits 0
without a fillet command; the earlier verified fillet cut exits 1 with its
retained refused operation. `git diff --check` passed. The two synthetic
refusal checks and their two smaller-size controls all behaved as expected.
