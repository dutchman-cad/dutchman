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
