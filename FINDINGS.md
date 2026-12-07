# RailCore replay investigation

## Current findings (supersede the earlier annular-cut explanation)

The affected source design is `8720ea4b-0a16-4bbf-91e6-afc4e5f48290.f3d`.
300ZL rows 584 / 586 / 588 are Extrude1 / Extrude2 / Extrude3 of one leaf.
The leaf has no base feature; row 589 belongs to another leaf.

Extrude2 is a reversed-profile-normal one-sided blind cut of 17.5 mm. Its
historical_faces fallback has the outer cap boundary at z=25, radius 9.5.
The decoder retains Sketch2 (reference ending `@232`) and loop indices `0,1`.
That sketch lives in a reference-sketch leaf and has concentric circles of
radii 9.5 and 4.0. The qualified sketch exists with two profiles. The original
8.750 mm message is a bounding-box-center difference, not assembly translation:
cutting the full cap removes the upper 17.5 mm of the cylinder.

The prior implementation restores the sketch selection in the traversal JSON,
which carries Sketch2 into the slice, but typed extraction copies the original
feature definition. Thus the historical-face fallback remains in the writer.
This explains why Sketch2 maps while the three extrudes remain blocked.

**Retaining all restored loops as an annulus is wrong.** A real conversion with
that change removed the position difference but produced volume 2,858.849315 mm³
instead of the original 6,061.310326 mm³. The difference is 3,202.461011 mm³.
Those values distinguish the annular cut from a central bore; the retained loop
list is candidate evidence, not a resolved selection. That trial also lost
previously mapped rows, so it is not retained as the solution.

The final approach keeps the decoded historical-face profile and the existing
successful output. Only when its complete replay differs, the writer retries
subsets of one retained sketch loop list, capped at three loops / seven subsets
and 120 seconds shared across the retry. Every candidate is checked against the
complete original shape. Exactly one match is required. Ties, unavailable
measurements, candidates that cannot map, offset planes, multiple ambiguous
features, or an exhausted budget retain the original result. Existing version,
placement, body count, bounds, volume, and area checks remain in force.

Synthetic tests exercise a unique complete-shape match, ties, and unavailable
measurements, with concentric loops sharing the same center. No native file
bytes are interpreted in Dutchman, and neither Cargo manifest nor lockfile is
changed in the worktree.

## Synthetic fixture repairs

The IR reader first printed `identity is invalid: synthetic:state#input`.
Both selected topology IDs needed a namespace segment. The next error was
`missing field native`; the selection now supplies a synthetic native label.
The fixture helper now prints the reader error on failure.

A third problem was positional assignment: the reader sorts features by ID,
so `features[1]` attached the metadata to the sketch builder. The test now finds
the extrude by ID. Its metadata-free slice omits the sketch, and its metadata
slice carries the sketch while preserving the decoded face fallback.

With these fixture repairs, temporarily forcing the prepared annular selection
into the typed part made the old implementation fail exactly on historical_faces
versus sketch_profiles. That trial passed all 694 core tests but the real file
proved its geometric assumption wrong, as described above. Final tests instead
cover preservation plus the writer's measured candidate choice.

## Baselines saved before overwrite

| File | Mapped | Rebuilt | Rows |
| --- | ---: | ---: | ---: |
| RailCore II 300ZL - Nov 2019 | 307 | 287 | 557 |
| RailCore II 300ZLT | 264 | 242 | 480 |

300ZL 584 / 586 / 588: blocked with the 8.750 mm position message.
300ZL 585 (Sketch2) and 591 map. Complete per-row snapshots were printed by the
worker, saved locally in `.lane/row-summaries.b64`, and embedded in `.check.sh`
for the final comparison. They contain all 557 and 480 rows, not just totals.

The failed annular trial's 300ZL totals were 300 / 280 / 550; its complete row
snapshot is `.lane/after-row-summaries.b64`. Do not use it as the baseline.

## Validation and infrastructure

All Cargo runs use cl-buildq. No local Cargo, git metadata writes, commits,
pushes, GitHub calls, or messages to anyone were made. Scratch/output lives in
`.lane`; the preexisting root scripts are retained as the batch entry points.

Several release attempts were killed by the worker's systemd-oomd, explicitly
reported as combined worker memory pressure rather than the job's 36 GiB limit:
1796619522.611466-c3afff6c, 1796626660.061502-73374548, and
1796629481.469060-9cbea250. Reducing release Cargo jobs to one did not avoid it.
The conversion harness now builds the debug CLI with one worker to avoid LTO.

Harness corrections: partial conversions return 1 with readable JSON reports;
print that exit status and validate the reports instead of aborting before the
comparison. The worker has no `rg`; its summary printing uses `grep`.

Before the candidate retry was added, the batches passed formatting, clippy,
694 core library tests, 598 SolidCraft library tests, and 603 history tests.
The rejected annular trial (1796631607.821583-b0df1f88) exited 1 after
4,909 seconds. 300ZLT also lost seven rows (257 mapped / 235 rebuilt / 473).
That trial is not the final implementation.

Final candidate batch 1796637105.636402-157a9568 has passed the targeted unique
shape / tie / unavailable-measurement test, formatting, clippy, all 694 core
library tests, all 599 SolidCraft library tests, and all 603 history tests.
The synthetic candidate history uses a square base followed by concentric cut
candidates; constructing those circles as new bodies correctly triggers the
existing source-area proof and was corrected during test development.

The row comparison counts duplicate report rows separately (a dictionary by
ordinal/kind/name would conflate repeated occurrences). Both original snapshots
are restored before conversion; every row must remain present, every previously
mapped row must remain mapped, and 300ZL 584/586/588 must map.

Local whitespace, shell syntax, Rust formatting, and changelog checks pass.
Final real-file comparisons remain pending while the batch runs.

## Assembly-specific retry path

Batch 1796637105.636402-157a9568 exited 1 after 3,635 seconds. Both reports
retained all baseline rows and mapped statuses (independently compared from the
saved snapshots), but 584/586/588 stayed blocked. The initial retry was hooked
only into the standalone writer. **Assembly conversion uses the separate
`assembly::prepare_history` path**, which had no retry. That path now uses the
same complete-shape candidate confirmation before partial-history fallback.
There is a synthetic regression test for assembly preparation itself, in addition
to the candidate-policy test. These latest changes still need validation.

Further corrections: use the normal measuring host for existing prefix proofs;
discard subsets that the mapper cannot emit, as existing inference does; retain
the fallback on unavailable measurements or ties. Try a retained selection when
the face cannot map as well as when its complete replay differs. Verification
Off skips the retry. Targets below the checked-in release window skip it. The
candidate list stores definitions only and creates one trial model at a time,
with a memory check before each clone.

The version-window refresh command failed on DNS. The implementation uses
`WINDOW_OLDEST`, preserves the 0.18.2 floor and all existing writer checks, and
has a synthetic older-target refusal assertion.

The first leaf-only diagnostic (1796640752.579253-3308005d) exited 101 after
1,653 seconds because a direct-part lookup by globally qualified feature ID
found no part. The archive's part models are nested. The replacement recurses
and selects the leaf by the decoded sketch reference ending @232 and signed
-17.5 distance. It will print the neutral leaf IR for `.lane` reuse and trace
the exact standalone retry path. Active job: 1796642615.037677-a0bff5ff.
Do not submit another job until that run prints EXIT. The temporary probe block
in `.check.sh` and environment-gated PROFILE logs must be removed before handoff.

The recursive lookup did find the leaf, but copying its large JSON through a shell argument exceeded ARG_MAX; that captured result was lost. The streaming rerun writes all output directly to `.lane/leaf-stream.log` and extracts the neutral IR into `.lane/leaf-wire.json`. It has already passed both targeted tests, including assembly preparation, before reading the archive. Active client session: 42404. buildq: queued dutchman job 1796644376.290170-177c875e (2 waiting for dutchman)

## Real-leaf confirmation and final validation

The streaming leaf probe 1796644376.290170-177c875e exited 0 after 1,753
seconds. Its neutral leaf IR is saved only under `.lane/leaf-wire.json`.
The trace reached a complete history whose original face replay differed by
8.750 mm. It measured three candidates: full cap -> position difference;
inner circle -> Matches; annulus -> volume difference 3,202.461011 mm³.
The matching source/replay volumes were 6,061.310326019808 / 6,061.310326019807
mm³, areas both 2,577.6767722704253 mm², and bounds, closed shell, analytic
face kinds, and parameters matched. The standalone leaf replay verified.

All temporary probe code and PROFILE output are removed. Confirmed regions now
use the existing inferred-profile report object (original_shape, one match,
number of candidates measured; no direct surface-distance value) and a Degraded
confirmation note. No profile-area flag or tolerance is overridden.

Final batch 1796646553.920283-e122007f is active (client session 10318), with
complete output in `.lane/final-check.log`. It has demonstrated the assembly
regression FAILS when only the new assembly retry is removed, then restored the
source and passed formatting, clippy, 694 core library tests, 600 SolidCraft
library tests, and 603 history tests. Both real-file conversions and the
multiplicity-preserving row comparison are still running. Wait for EXIT.

## Final status: requested validation complete

Batch 1796646553.920283-e122007f exited **0** after 3,718 seconds. The temporary
old-assembly-path run failed its named regression as expected; restored-source
formatting, clippy, 694 core library tests, 600 SolidCraft library tests, and
603 history tests passed. The diagnostic probe and temporary negative-test
control block have been removed from the handoff scripts; production tracing
is removed.

| File | Before mapped / rebuilt / rows | After mapped / rebuilt / rows |
| --- | --- | --- |
| 300ZL | 307 / 287 / 557 | 312 / 292 / 559 |
| 300ZLT | 264 / 242 / 480 | 269 / 247 / 482 |

300ZL 584/586/588: blocked -> mapped. 300ZLT 412/414/416: blocked -> mapped.
Additional Sketch1/Sketch3 rows are 583/587 and 411/415. Counter-based comparisons
preserving duplicate-row multiplicity found **zero missing rows and zero lost
mapped statuses in both files**. The individual conversion commands return 1
for other partial histories; the validation batch exits 0 because the requested
success conditions pass.

Final row snapshots are `.lane/recovered-final-rows.json`; complete validation
output is `.lane/final-check.log`. These diagnostic artifacts and these notes
are not PR fixtures. The handoff description is self-contained in
`LANE-PR-BODY.md`. Release validation and remaining CI checks still need a worker;
release attempts were killed by shared-worker memory pressure. The dynamic
release-window refresh failed DNS; the checked-in window guard is tested.
