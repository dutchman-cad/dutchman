# Diagnose a distant historical blend pick

Use the owner's local lanejob/m.sh probe to obtain enum-only details and sampled
edge distances at mapped checkpoints. Do not copy native files or decoded
geometry into tests or issues. Source feature numbers are one-based report rows.
The probe prints only allowlisted enum values, counts and distances. Raw CADIR,
CLI scripts/results and logs stay private under .lane.

A missing stored state defers diagnosis to the next mapped checkpoint with a
state of its own. Never compare a later native state against the earlier rebuilt
body: that would attribute the intervening intended geometry to a writer error.
The first reported jump brackets the interval between comparable checkpoints.
Partial source states and estimated curved carriers limit that conclusion.
Unsupported edges make the directed nearest distance an upper bound; a positive
upper bound cannot establish divergence. Body-count differences are reported
separately, since snapshot membership may describe only part of the model.

## Writer review candidates

The owner summary available during this review identifies a matching checkpoint
and a later differing blend pick, but does not identify the intervening feature
kinds. The next probe run prints those kinds and selects the following candidate
checks automatically. These are mechanisms to investigate, not established bugs.

| Reported kind | Writer and potential displacement mechanism | Code review finding |
| --- | --- | --- |
| extrude | history/extrude.rs: length/parameter binding, symmetric extent, taper sign, start offset | mm() emits explicit mm. Symmetric extent writes total_distance. Parameter binding distinguishes TotalDistance from AlongDistance. Two-sided taper follows side travel and swaps with the selected first side. Profile-plane offsets follow the sketch normal; from-face offsets follow travel. No incorrect conversion is established. |
| thread | history/thread.rs: diameter/radius basis and face-normal direction | Class diameter is divided by two before subtracting the input radius. An inward cylinder reverses the offset-face sign. This can intentionally displace an edge slightly; it is a priority checkpoint if a thread appears in the interval. Existing radius/placement evidence and replay checks must remain. |
| chamfer, fillet | history/blend.rs: radius/setback expression, angle and face order | Chamfer distance and angle are distinct; angles convert radians to degrees. Unequal setbacks need face-order proof. A wrong selection or parameter basis could change an edge, but no such error is established by the supplied counts. |
| combine, boolean | history/modify.rs: operand binding and operation kind | combine() binds target/tools and accepts join/cut/intersect without a geometric offset. A wrong operand can change a boundary, but is not a unit or symmetric-distance conversion. |
| move, scale, pattern, mirror | Transform or layout writer: translation/spacing units, frame, scale origin, operand binding | Inspect only if these enums appear. No supplied checkpoint evidence identifies these operations as participants. Progressively scaled patterns are explicitly refused by history/pattern.rs. |
| draft, offset_face, shell, revolve, sweep, loft | Angle, offset/thickness sign, axis or section/path frame | Conditional candidates only. The enum summary must identify which writer is actually present before attributing the mismatch. |

No geometry mapping change follows from the supplied counts alone. First repair
the probe's unsupported-curve failure, then use the next enum/distance summary to
select a synthetic writer regression. Keep all ambiguity and replay refusals.

The probe regression uses generic segments and circles constructed in Python.
It verifies that an unsupported full circle cannot hide a matching straight edge,
that a measured full circle has usable distances, that missing states defer to a
later matching checkpoint, and that enum-only output excludes arbitrary strings.

## Diagnose a one-sided join from a face

The owner-run probe now prints the termination and start enums, offset sign and
its ratio to stated blind length, taper presence/sign, and direction relative to
the sketch normal. Direction is a tagged CADIR object; printing that object as a
string enum previously produced unknown. This did not mean extrude::forward()
saw an unknown direction: profile_normal maps to positive travel,
reversed_profile_normal to negative travel, and explicit vectors are checked
against the sketch normal. Unknown tagged directions are refused by the writer.

For cap diagnosis the probe reads the emitted sketch frame and From pick using
the report's output ID. It independently obtains the source start plane from the
resolved source plane or historical input-face boundary. A slanted or missing
source start plane makes this diagnosis unavailable. The signed difference
between the written pick and that plane is normalized by stated blind length.
This can distinguish a wrong start pick from an incorrect extrusion distance.

Deviating source samples are classified by height as start, far cap, or
side-or-existing-body. The last class is deliberately not a claim that a sample
belongs to a generated wall: join snapshots can also include the old body's
edges. The observed extrusion span uses only rebuilt straight edges parallel to
travel with an endpoint on the independent source start plane. All such spans
must agree. Otherwise cap diagnosis reports an ambiguous or unavailable span;
the joined body's overall bounding box is never substituted for extrusion length.
When unique, the probe prints stated/observed length and short, long, flipped or
matches. These are diagnostic witnesses, not permission to change geometry.

A top-level to_face extent is supported by the hole writer. The earlier enum
allowlist omitted hole, so hole rows were printed as unknown. The probe now
includes hole and its operation enum. In history/hole.rs a to-face hole resolves
an entry/terminal face and requires the terminal plane to be ahead and normal
to the hole axis. An ordinary hole writes a To Object pick; a drilled or angled
bottom uses a computed depth with the bottom-depth convention. Thus a to_face
extent alone does not identify an extrude, and unknown in the probe does not
mean the operation was unknown to the writer. The next summary confirms the
actual operation rather than guessing from the extent alone.

For a blind one-sided join, the current code chooses the profile, validates
travel, maps the blind distance, binds its parameter, resolves the start face,
and adds any start offset along travel. The supplied summary establishes the
first differing checkpoint but does not establish whether its region, start
face, parameter expression or travel is wrong. Do not reverse travel or move
a cap solely to fit that summary. Obtain the ratio and classification output
before constructing a synthetic writer regression. The synthetic probe tests
exercise wrong starts and short, long and flipped spans using invented geometry;
they do not establish the cause in a private design.

## Re-anchor the drafted section

Once a parallel displaced start is established as the cause, the one-sided blind
writer copies the selected emitted sketch onto the start plane. Local curve IDs,
construction flags and profile region selection stay the same. Points and curves
are fixed, dimension constraints are dropped, and external links are refused.
Only the helper's plane changes: its origin is the source sketch origin plus its
unit normal times the resolved signed start height, including any start offset.
This also handles travel opposite to the normal without changing taper sign.
The extrusion then has no From pick or start offset; its original blind length,
direction and operation run from that helper. Existing target gates and face
proofs remain. Slanted starts and non-blind/multi-sided displaced drafts refuse.

The helper is reported with history/extrude-start-profile and linked to its source
row's output IDs. A replay test constructs an inward-tapered join on a synthetic
cube and checks both the unchanged projected start and the tapered far section.

## Verify the prescribed interpretation, do not select one by fitting

The current design-history projection explicitly refuses extrusion operations
that state draft (crates/dutchman-core/src/design_history/ops.rs). The legacy model
row consumed by this writer has a draft angle but no separate reference-plane
field. It is therefore incorrect to claim that the projected design layer proves
that every private source uses a start-relative taper. Its stated angle is kept;
the writer does not choose another reference or reverse its sign to fit samples.

The prescribed translated-start construction now requires a source result edge
checkpoint (or the immediate next native input). Its private sample marker is
removed before rendering. After existing input proofs, the result is rolled to
its own output ID and every stored edge endpoint/interior sample must lie on a
rebuilt edge within the existing tolerance. Missing evidence or a mismatch cuts
history at this feature. Circular containment away from known samples requires
measured carriers, never the probe's fitted circles. This is a directed sample
check, not a proof of complete B-rep identity; existing body comparisons remain.

Untapered reversed blind face starts also translate their section to the resolved
start, then use negative travel and the stated length. Their result checkpoint
must pass the same check. This avoids depending on From's interpretation of a
reverse endpoint measured at an earlier sketch plane.

The local probe reconstructs the original source sketch frame for helper paths
and reports the helper plane offset and translation as ratios of stated length.
It classifies deviating samples at start, far cap or side/existing body, and for
line-loop or single-circle profiles prints normalized residuals under start,
sketch and direction-signed taper references. These residuals are diagnostic;
they never choose the writer's output. Non-simple profiles and missing source
frames explicitly remain unavailable. Owner-run measurements are still required
to establish which reference the private source uses; its first divergent sample
summary alone cannot establish that semantic interpretation.
