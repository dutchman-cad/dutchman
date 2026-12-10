# Investigation

Private inputs and diagnostic artifacts remain outside the tracked change. No source
names, dimensions, geometry, or identifiers are reproduced here.

- Canvas blocker: neutral `reference_image` operations already map to NotNeeded.
  Native `Canvas` operations did not. Added the same non-blocking classification for
  that exact native class, independent of editable names. Synthetic regression covers
  continuation and rejects an unrelated native operation named Canvas. The old report
  records 3 of 6 history rows rebuilt. New counts require conversion with a new binary;
  the native class itself still needs confirmation from a decoded source model.
- Relative sketch/body placement: blocked, not fixed. The old container contains
  1 imported geometry feature and 3 reference sketches, with 1 component and
  1 occurrence. No neutral source model or usable prebuilt Dutchman/cadmpeg decoder
  was available at the checked executable locations. Comparing the source sketch
  frames and body placement with the member's STEP is therefore still required.
  No corrective translation or rotation has been guessed. The report contains
  `f3d/assembly.operation-table-pose-native` for 1 unresolved operation table;
  cadmpeg must resolve that pose before it can establish whether it explains the
  mismatch. This is evidence of missing placement information, not proof of cause.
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
