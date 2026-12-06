# RailCore replay investigation

## Comparison frame

`assembly::prepare_history` maps and checks the leaf `part` before assembly placement.
`SolidCraftWriter::check` builds the original with `Live::Original` and
`stand_up = false`; the replay uses the same standalone part frame.
`document::history_design` suppresses the history for the original comparison.
No occurrence is selected for this check. Assembly placement is applied later.

`verify::parse` derives each body's center from its bounding box, not its center
of mass. `match_bodies` checks center placement before bounds, volume, and area.
Consequently a different height can produce the reported position difference;
the message alone does not establish an occurrence translation.

## Extent mapping

`history::extrude::extent` writes `direction = positive` or `negative` for
`one_sided`, with `distance` holding a positive length. Only source `symmetric`
extents write `direction = symmetric` and `convention = total_distance`.
`side` refuses nonpositive blind lengths. `Context::bound_parameter` and
`owned_parameter` write `abs(name)` for a negative source parameter: direction
is carried separately. These initial code-path observations are supplemented by the source evidence
below.

## Baseline execution

The first queued attempt exited 127 because worktree synchronization omitted
the ignored `.lane/before.sh`. An explicit `.lane` dependency was not present
on the remote worker, so that queued attempt was canceled. The replacement
passes the same script as a shell argument and declares only the two required
fixture/release inputs. All generated logs and conversion files go under
`.lane/before`.

Baseline job: `1796583409.460876-74f64247` (aurora), exit 0. Results below.

## Root cause established from the decoded leaf part

The affected source design is `8720ea4b-0a16-4bbf-91e6-afc4e5f48290.f3d`.
The leaf holding ordinals 584/586/588 has **no base feature**. Ordinal 589,
`Base Feature1`, belongs to the separate `Leadscrew Coupler` leaf. Before the
fix, the affected leaf contains Sketch1 and Sketch3, but not Sketch2.

The decoded Extrude2 operation is already normalized to
`direction.kind = reversed_profile_normal`,
`extent.kind = one_sided`, `extent.side.termination.kind = blind`, and
`extent.side.termination.length = 17.5`. Its signed source parameter `d5`
and `source_properties.extrude_to_distance` are both -17.5. The positive
CADIR magnitude and separate reversed direction agree: this is not symmetric
extrusion or a double sign.

The problem is its `profile.value.kind = historical_faces`: that fallback
selects input face `...Extrude2:277:4:32`. Its only decoded circular boundary
has radius 9.5 at z=25. It is the entire cylinder cap. Meanwhile
`source_properties.historical_face_sketch` retains
`f3d:model:sketch#f3d%3AFusionAssetName[Active]/Design1/BulkStream.dat@232`, and
`historical_face_profiles` retains `0,1`. The original Sketch2 has concentric
circles of radii 9.5 and 4.0 at z=25. That sketch remains in the separate
reference-sketch leaf, but is not reached by the historical-face profile when
Dutchman slices the solid-producing leaf.

Thus the old mapper builds a full-disk cut, leaving a cylinder ending at z=7.5,
instead of the annular cut. Its box center is z=3.75 rather than z=12.5:
`12.5 - 3.75 = 8.75`. This explains the exact reported distance without an
occurrence translation or a symmetric extent.

The fix restores the resolved sketch selection from those two decoded metadata
fields **before component extraction**. It resolves the sketch in the same
linked-design namespace, requires every index to exist, and retains the old
fallback when metadata cannot resolve. Existing sketch placement proofs still
choose the frame; the existing sketch profile mapper treats the nested selected
loops as outer boundary plus hole. No verification tolerance or comparison is
changed, and no native bytes are decoded in Dutchman.

### Extents written by the mapper

| Row | Feature | Operation and sketch plane | SolidCraft extent |
| --- | --- | --- | --- |
| 584 | Extrude1 | `new_body`, XY at z=0, radius 9.5 | `direction: positive`, `distance: d2` (25 mm) |
| 586 | Extrude2 | `cut`, z=25; old fallback disk vs restored annulus | `direction: negative`, `distance: abs(d5)` (17.5 mm) |
| 588 | Extrude3 | `cut`, Sketch3 at z=7.5, selected radius-2.5 loop | `direction: negative`, `distance: 0 mm`, `to` on the z=0 face |

These extent values follow the decoded definitions and mapper branches; the
pre-fix final document clips failed extrudes, so it cannot be used as a full
serialized dump of the failed replay. The diagnostic leaf conversion reproduces
the mismatch, and its source dump establishes the lost Sketch2 and full-cap
fallback. The temporary diagnostic test was removed after inspection. It exited
101 after additionally trying to convert a reference-only leaf with no solids;
that diagnostic failure is not a regression test failure.

## Initial before results

| File | Mapped | Rebuilt | Feature rows |
| --- | ---: | ---: | ---: |
| RailCore II 300ZL - Nov 2019 | 306 | 286 | 556 |
| RailCore II 300ZLT | 264 | 242 | 480 |

The initial `.r300.sh` prints the requested row interval only for the 300ZL:

```text
580 base_feature Base Feature1 mapped
581 cosmetic_thread Thread1 mapped
582 extrude Extrude1 mapped
584 extrude Extrude1 blocked | replay differs (a body sits 8.750 mm from the original's position)
586 extrude Extrude2 blocked | replay differs (a body sits 8.750 mm from the original's position)
588 extrude Extrude3 blocked | replay differs (a body sits 8.750 mm from the original's position)
589 base_feature Base Feature1 mapped
590 base_feature Base Feature1 mapped
592 extrude Extrude1 mapped
585 sketch Sketch2 mapped
591 sketch Sketch1 mapped
```

Rows 583 and 587 were absent from that report interval. The baseline job exited
0 in 1,486 seconds. Full files were not returned: buildq classified the fixture
input as private, allowing only counts artifacts back. Later jobs do not retain
ignored `.lane` files from earlier runs. Follow-up scripts print the relevant
evidence before exiting instead.

## Validation status at the 90-minute wait limit

The implementation and two synthetic regression tests are written. The temporary
public-file diagnostic test is removed. The existing closing-brace correction in
`crates/dutchman-solidcraft/tests/history.rs` was present on entry and is preserved.

Passed:

- Initial `.r300.sh` baseline batch: exit 0, both file totals above.
- Formatting job `1796586388.460128-256a61c8`: `cargo fmt --all`, exit 0.
  The final changed Rust files were also formatted with rustfmt afterward.
- `git diff --check`: exit 0 on the final changes.
- `python3 scripts/changelog.py check`: exit 0 on the final fragment.
- Final `git diff -- Cargo.toml Cargo.lock`: empty; neither file was edited here.

**Blocked / not established:** validation batch
`1796586495.763332-fb5265ca`, queued at 19:48:15 UTC on December 6, was still
active at 21:18:50 UTC, more than 90 minutes later. Its last output was
`Compiling dutchman-core`; it had not returned a test result or exit status.
The batch contains, in order:

```sh
cargo test --release -j 3 -p dutchman-core historical_face_metadata -- --nocapture
cargo fmt --all --check
cargo clippy -j 3 -p dutchman-core -p dutchman-solidcraft --all-targets -- -D warnings
cargo test --release -j 3 -p dutchman-solidcraft --lib --test history
```

The first command accidentally omitted `--lib`, so it may compile additional
integration targets before running the two filtered tests. No full test suite
was requested or run by that filter. The batch has not reported whether those
tests pass. The later formatting check, clippy, and SolidCraft tests likewise
have no completion result; **they must not be described as clean or passing**.
The remote Cargo invocations resolved the supplied cadmpeg pin into their worker
lockfile; the worktree's Cargo files remain unchanged.

**Blocked:** the after `.r300.sh` run and its mapped/rebuilt totals and rows for
both files. The one-batched-job-at-a-time rule prevents starting it while the
validation job is active. `.lane/after.sh` is prepared to run the supplied script
with all artifacts under `.lane/after` and print rows 580–592 for both files.
The original baseline script did not print that interval for 300ZLT, so its
before rows are also unavailable. They must be obtained from another baseline
conversion; no values have been invented or copied from the 300ZL report.

The geometry fix is therefore **not yet confirmed by a RailCore after conversion**.
The source evidence identifies the lost annular sketch selection, and the change
restores it without relaxing verification, but successful compilation, regression
test results, clippy, and the final replay measurements remain required.
