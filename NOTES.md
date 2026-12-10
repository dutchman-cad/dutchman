# Generated pattern and mirror seeds

The synthetic repetition adapter now expresses generated-body selections as named,
resolved body picks pinned immediately after their producer. The design-history
pattern projector converts this supported form to generated body operands, records
the producer dependency, and rejects forward references and mismatched producers.
Pattern and mirror layouts share this seed path. The existing SolidCraft body mapper
retains its proof of captured results and its version-specific named refusals.

Per-test disposition (not executed; CI must verify):
- `body_patterns_resolve_generated_and_input_state_seeds`: generated case now passes
  through the typed adapter and projector. Historical single/multiple-body cases
  retain the existing path and exact refusal expectation.
- `body_patterns_use_names_assigned_by_earlier_features`: unchanged named-body path.
- `unresolved_pattern_seeds_and_mixed_seed_kinds_have_specific_refusals`: unchanged
  unread and mixed-selection paths; no expected reason edited.
- `patterns_refuse_unnamed_bodies_and_excessive_rectangular_products`: unchanged
  body-name and layout limits; no expected reason edited.
- `body_mirrors_select_named_bodies_and_keep_the_plane`: unchanged mirror layout;
  generated operands use the same seed projector as linear patterns.
- New source test `generated_body_seeds_keep_the_producer_state_and_dependency`:
  covers typed projection, dependency, future producer and mismatched producer.
- New adapter test `generated_bodies_are_picked_after_their_producer`: checks schema
  deserialization, history anchor and resolved identity.

Selections spanning multiple producer states remain unrepresentable as one pinned
selection in the synthetic adapter and retain its refusal; this change does not
invent a common stored state. No existing golden or negative expectation changed.

Checks: cargo fmt --all and git diff --check passed. No tests run locally, as
requested. CI still needs the core source tests and SolidCraft history tests.
