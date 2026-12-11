# sw3 topology

The 38 assigned Windows failures group into missing input topology (17), earlier
body face ownership (13), hole face proof (6), and input topology ownership (2).
Reproduce the grouping with `.lane/group-failures.py`; the per-test inventory is
in `.lane/failure-groups.md`. No expectations were changed.

## Changes

- Missing input topology: sample stored inputs for extrudes and revolves as well
  as dress-up operations. Translate synthetic input evaluations after stored
  outputs, so outputs at the same timeline position cannot replace the inputs.
- Earlier body face ownership and hole face proof: project final output bindings
  from evaluated states when the body first appears after the feature and its
  face identities match the final body's faces. Historical body imports remain
  separate. This supplies the earlier named body used by existing face proofs.
- Historical hole fixtures now explicitly list the edges whose sampled geometry
  they supply. Membership remains authoritative; the adapter does not resurrect
  edges removed by negative fixtures.
- Input ownership failures use the same evaluation ordering correction; the
  original refusal expectations remain unchanged.

Shared helpers changed: legacy.rs (evaluation ordering only), design_history
mod.rs (extrude/revolve sampling and final output bindings), states.rs (derive
final output bindings). Added regression coverage for final outputs versus
already-present bodies and for projected historical face inputs.

## Validation and remaining work

No tests can run in this lane, per the brief. All 38 assigned tests require CI
validation; none is claimed passing from source inspection alone. In particular,
negative refusal reasons, cylindrical hole inputs, and flange ownership need
confirmation. Any failures remaining after these changes need their new first
failure line before a further correction; the original 38-row inventory is kept.

`cargo fmt --all`, `git diff --check`, and `python3 scripts/changelog.py check`
passed. No buildq job was submitted. Changes are uncommitted for the draft runner.
