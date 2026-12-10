# Split and Copies follow-up

Baseline: 631d4587, cadmpeg 20300339a8. Changes remain unstaged.
This is partial implementation, not a claim that the 13 tests pass.

## Changes

S1: legacy_body accepts historical body targets (previously it always looked for
faces). body::normalize dispatches Split targets/tools by a single resolved
identity when the pick names a producing feature. body::project preserves a body
selection's input state when its identities belong to that consumer's topology.
No final geometry is used to manufacture historical geometry.

C1: legacy_dress_up retains unread body selections and mixed feature/body picks.
pattern::seeds forwards unread body seeds to the existing specific mapper refusal,
retains input-state body selections, and identifies mixed feature/body seeds.

C3: curve-driven layouts retain unread and absent paths as typed selections;
pattern::path reports the existing native/unresolved path reasons. Split reports
the existing splitting-face-form refusal when no input topology is available.

C2: legacy_dress_up expresses linear_offsets/circular_angles as neighbor spacing
lists and unresolved layouts as typed native layouts, so the existing mapper can
identify the unsupported option instead of seeing a generic native feature.

Shared helper change: body::selection_kind is used only by Split normalization;
legacy_body::selection's historical branch now chooses the requested topology
kind. Other feature kinds and writer version gates were not changed.

## Per-test disposition (all runtime results unverified)

- a_split_of_a_body_that_exists_only_earlier_imports_it_first: S1 repairs the
  historical target adapter and preserves its input state. CI must verify the
  consumed-history-body import and missing-history refusal.
- a_feature_pattern_names_its_seed: basic feature/linear translation already
  exists at this head; C1 retains that path. Requires CI confirmation.
- a_mirror_of_features_becomes_a_solidcraft_mirror: basic feature/mirror
  translation already exists at this head; requires CI confirmation.
- body_patterns_resolve_generated_and_input_state_seeds: C1 repairs the historical
  input-state branch. REMAINS: generated body selections are not translated by the
  adapter; they still fall back to native. The local result identity needs a
  faithful design/evaluation representation, not an invented global BodyId.
- composite_mirror_chains_refuse_unrepresentable_stages_and_excessive_products:
  existing composite translation plus C1 body seeds reaches the mapper's product
  limit and intermediate-body-name refusals. Requires CI confirmation.
- pattern_refusals_identify_the_unrepresentable_option: C2 repairs explicit
  offset/angle and unresolved layout cases; existing scale/count/composite paths
  remain. C3 repairs native and absent curve-driven path refusals.
- unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals: C1 repairs
  unread body, face, and mixed feature/body cases; requires CI confirmation.
- a_body_split_by_a_flat_face_splits_along_its_plane: S1 lets the resolved face
  tool dispatch as faces, reaching the existing historical planar-face mapper.
- a_body_split_by_two_separate_coplanar_faces_splits_along_their_plane: S1 uses
  the same historical face-tool path; existing coplanarity checks remain.
- a_split_by_separate_faces_on_different_planes_is_refused_for_that_reason: S1
  reaches the existing coplanarity check; the expectation is unchanged.
- a_split_by_a_face_that_is_not_flat_or_not_one_is_refused_for_that_reason: S1
  reaches the historical tool mapper; flatness/count expectations are unchanged.
- new_split_paths_flatten_with_a_named_reason_below_the_release_window: S1
  repairs dispatch; all existing writer version checks remain. Requires CI.
- splitting_by_faces_of_the_final_model_is_refused_by_name: C3 retains the
  named splitting-face-form refusal when Split has no input topology; no face
  geometry is inferred from the final model.

## Validation

Passed: cargo fmt --all; git diff --check.
Added source unit tests for resolved Split dispatch/ambiguous identities and
unread pattern seeds, plus adapter schema regression tests for repetition rows.
No tests or builds run, no buildq jobs started, as required by the brief.
CI still needs to compile/run dutchman-core tests and all 13 history cases;
SolidCraft CLI round trips and negative/version-gate assertions are unverified.
The generated seed gap above remains implementation work, not merely a test
waiting for a machine. A faithful local-result name and result-topology evaluation
translation are still needed; this lane does not claim full acceptance.
