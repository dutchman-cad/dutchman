# Investigation

Private inputs and diagnostic artifacts remain outside the tracked change. No source
names, dimensions, geometry, or identifiers are reproduced here.

- Canvas blocker: neutral `reference_image` operations already map to NotNeeded.
  Native `Canvas` operations did not. Added the same non-blocking classification for
  that exact native class, independent of editable names. Synthetic regression covers
  continuation and rejects an unrelated native operation named Canvas. The old report
  records 3 of 6 history rows rebuilt. New counts require conversion with a new binary;
  the native class itself still needs confirmation from a decoded source model.
- Relative sketch/body placement: blocked, not fixed. The saved container has
  1 import and 3 reference sketches in the same component, under 1 identity
  occurrence. The import has no feature-local transform. Thus a different saved
  occurrence placement for the body and sketches is ruled out. Two sketch planes
  are origin planes; the third is parallel, with reversed in-plane axes and only
  a normal-direction origin offset. No in-plane plane-origin translation is
  present in these saved sketch frames. This does not prove their curve coordinates
  or the imported geometry are in the correct source frame.
  The writer attaches reference sketches to the import component and preserves
  their mapped planes; its global orientation transform affects their shared
  occurrence. A global orientation choice cannot by itself explain relative drift.
  The report records 1 operation table without a unique admitted direct occurrence
  frame (`f3d/assembly.operation-table-pose-native`). This is a candidate upstream
  gap, not an established cause: neither the expected frame nor a differing decoded
  field has been measured, so no exact cadmpeg defect is claimed.
  Released decoder help was inspected: inspect exposes a report, contents exposes
  a listing, and convert offers a replay script, but none of their advertised
  options exposes the full neutral IR. A source-frame comparison still needs a
  CADIR-capable decoder or a diagnostic build. Native records were not parsed in
  Dutchman or with an ad hoc native-file probe.
- `f3d/settings.up-axis-unrecognized`: cadmpeg reports conflicting settings copies
  and cannot admit a document axis. Dutchman explicitly keeps the source axes.
  This global orientation choice cannot explain a relative sketch/body translation.
  Resolving those native settings belongs in cadmpeg; no Dutchman axis guess added.
- `sketch.curve-unprofiled`: cadmpeg found a curve outside closed profile loops.
  That alone does not establish a missing solid profile. Native loop membership
  resolution belongs in cadmpeg; no automatic closing or invented geometry added.
- `feature.profile-region-hole-inferred`: cadmpeg inferred holes for 1 profile
  selection. Exact native selection membership remains a cadmpeg responsibility.
  No inferred hole membership has been promoted to an exact source claim here.
- `appearance.reference-image-native`: cadmpeg retained 2 reference-image timeline
  objects without neutral image-plane bindings. Skipping the geometry-free timeline
  operation is handled here; recovering pixels and image-plane bindings requires
  cadmpeg. This change does not claim to display reference images in SolidCraft.

Verification: formatting passed. The release-window lookup could not resolve its
network host. No new builds were run on this machine. Targeted Rust regression and
released-tool source/STEP placement comparisons remain to run; full CI is required.
A light buildq job for released SolidCraft measurements was submitted and queued
with 6 jobs waiting; no EXIT or measurement result was obtained during this lane.

Round 2 verification: inspected the saved container's feature/component/occurrence
structure and the writer's plane and reference-sketch mapping. Released CLI help
commands succeeded. Submitted a light buildq job to evaluate the saved conversion
and the independent STEP with the released geometry CLI. It queued with 6 waiting;
no EXIT or geometry measurements were obtained. Per the lane's queue rule, this
lane does not wait for a machine. Evaluation, source IR capture, and comparison of
body bounds against sketch frames remain blocked on that diagnostic execution.
No placement code, synthetic regression, or changelog fragment was added because
an exact cause and justified correction have not been established. The earlier
canvas fix and its synthetic regression are already committed in this branch.
