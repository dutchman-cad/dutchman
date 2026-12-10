# Native feature follow-up

Baseline: 3eb0ee46, cadmpeg 20300339a8. Changes are uncommitted.
This is partial implementation, not full acceptance or a green-CI claim.

## Shared repaired paths

legacy_body.rs and legacy_dress_up.rs manufactured native picks for already
resolved body/face/edge identities. Those picks were rejected by body.rs::named
and moved_bodies. The adapters now use feature-result picks with explicit resolved
identities. named accepts one resolved identity of the requested topology kind,
retains duplicate/size/type checks and refuses context/domain/native options.
Historical faces still require membership in the consumer's input topology.

ops.rs read face-origin fields outside the typed value payload. It now reads the
payload. Historical face profiles now reach extrusion/revolution as historical
profiles rather than requiring a sketch carrier. legacy.rs encodes these profiles
and historical hole starts. pattern.rs preserves resolved body seeds rather than
replacing them with unresolved bodies.

Source regressions: body/tests.rs resolved identity/type/instance rejection and
historical membership; ops.rs face_extent_tests typed origin and face profile;
pattern.rs resolved_body_tests body seed preservation. No expectations changed.

## Per-kind status and expected follow-up

- Face extent: face_ended_extrude -> legacy::extrude/side_end -> ops::extrude,
  extent::extrude_selected -> body::historical. Typed face-origin payload fixed;
  resolved picks no longer fail the strict body selector. Final-face selections
  without input topology still need a distinct proven final-face projection.
  Run resolved_face_ends_and_starts_use_solidcraft_picks and the entire extent
  negative/version-gate matrix. Not all 22 cases are established fixed.
- Face extrude: face_extrude -> legacy::extrude -> ops::swept_profile ->
  body::historical. Adapter previously required whole_sketch; projector required
  a sketch carrier. Both repaired for resolved historical faces. Run the 14
  Face extrude cases, including replay and refusal cases; results unverified.
- Hole: historical start selectors previously failed face_ids in legacy::hole.
  Now encoded with body::selection, retaining explicit resolved identities.
  Run historical plane/cylinder and unsupported-hole matrices. Unsupported
  shapes/ends and unresolved entries still need dedicated typed encodings;
  the complete set is not repaired.
- Modify: modifying -> legacy_body::operation -> body::project for moves;
  legacy_dress_up::operation -> pattern::seeds for mirrors. Removed fabricated
  native pick metadata and retained resolved body seeds. Run body_moves_* and
  body_mirrors_select_named_bodies_and_keep_the_plane. Unsupported option
  preservation requires further audit.
- Boolean: booleans_map_target_tools_operation_and_retention -> legacy_body
  combine -> body::project/selection. Resolved picks now reach the shared selector.
  Run both Boolean tests; destination handling still needs dedicated audit.
- Split: split_body/split_face -> legacy_body -> body::project/historical.
  Same resolved-pick repair applies. Run seven Split cases and split-face tests;
  missing input geometry remains a refusal, not inferred from final bodies.
- Block / Ring: existing legacy_sketches::translate already handles profile and
  region operands. No new repair to those paths here. Remaining 10/3 failures
  require tracing against the current head and typed region/primitive projection.
- Copies: existing legacy_dress_up pattern translation handles several layouts.
  Body picks benefit from the shared repair, but feature/composite layout
  refusals need further tracing; the six cases are not established fixed.
- Sheet wall / Plate: legacy_sweeps sheet operations -> sheet.rs. Resolved edge
  picks no longer carry fabricated native metadata. Attached-plate encoding and
  sheet projector coverage still need tracing; four cases each remain unverified.
- Draft1: legacy_dress_up draft -> dress_up::project. Resolved face picks benefit
  from the shared repair. Pull/neutral-plane encoding and specific refusal reasons
  still need tracing; four cases remain unverified.
- Through cut: legacy::extrude/side_end -> extent projector. No dedicated repair;
  mixed through-all extents still need diagnosis and negative-reason checks.
- Paste: no dedicated repair. Adapter lacks paste translation; a typed stored
  copy with correct origin/body state needs implementation.
- Other TSV entries (Sketch, datum, Ball, Edge treatment, BaseFlange, Profile):
  not fully traced or repaired by this change.

## Validation

Passed: cargo fmt --all; git diff --check; python3 scripts/changelog.py check.
No cargo builds/tests run on fleet. No buildq job started or left queued.
Still required in CI: compile and run the new dutchman-core source tests and
all supplied dutchman-solidcraft history cases, especially negative refusals.
Supported-release round trips require solidcraft-cli. Remaining implementation
above is outstanding; machine policy prevents local Rust execution but is not
an implementation blocker.
