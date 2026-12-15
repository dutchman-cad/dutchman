# Typed thin extrusion bridge

The agreement check is in `crates/dutchman-solidcraft/src/history/thin.rs:35`.
Before this change its profile comparison (formerly lines 108–126) required the
model projection to use `sketch_entities`. A whole-sketch projection was refused
before the typed wall could reach the writer, even if its sketch and complete
curve selection agreed. This is a concrete representation mismatch found in the
bridge; the private member file was not read, so its exact failing field has not
been confirmed.

The mapping copy now expands a whole-sketch model profile to non-construction
curves and compares the typed selection against those curves or the same whole
sketch (`thin.rs:116`). The model-history extrusion has no typed wall field at
this seam: the wall is deliberately carried by the paired typed body, read at
`thin.rs:167`, and emitted as SolidCraft thin curves, thickness, and side. No
native bytes or settings are decoded here. Explicit entity projections retain
their exact comparison. Direction, start, span, Boolean, identity, options, end
and corner checks, and the existing SolidCraft version gate remain in force.
Left/right wall sides still receive a named refusal; no sign conversion is guessed.

Synthetic tests in `crates/dutchman-solidcraft/tests/onshape.rs` exercise a
whole-sketch projection paired with typed one-side thickness, both supported
sides, a direction disagreement, and an unsupported directional side. Existing
profile-mismatch and older-target tests remain in place.

Validation: no cargo commands run, per brief. Standalone rustfmt was unavailable.
Compilation, formatting, targeted thin-wall tests, and replay validation remain
for CI. This change does not establish that the private feature now maps; another
strict agreement check may still explain its reported stop.

---

# Thin extrusion diagnostics, round 2

## Done

The typed thin-extrude bridge now names the disagreeing field instead of
returning the same refusal for unrelated comparisons. Diagnostics distinguish
feature identity, operation, body kind, options, start/origin, direction,
span/extent, boolean, and profile/curves. Thickness and wall-side refusals
continue to name their unsupported semantics. No new wall semantics are inferred.
A synthetic one-side operation tests independent field disagreements.
Documentation and a changelog fragment describe the diagnostic change.

## Measurement blocked

The brief reports a round-1 baseline of 16 mapped features out of 39, stopping
at Extrude13. That is supplied evidence, not a new measurement.

The first aurora job (1796966788.099531-c984aaf0) exited 127 before building:
the ignored .lane/measure.sh was not copied to the worker. The corrected job
(1796967300.139786-e43b834d) passed the script inline, requested the private input
with --needs, and stayed queued for the full 90-minute wait. Aurora repeatedly
reported insufficient memory commitment headroom (for example, 75 + 36 GB
against a 76 GB cap). It was canceled while still waiting after that limit.

The corrected batch requested:
- cargo build -p dutchman --release -j 2 --locked --config profile.release.lto=false --config profile.release.codegen-units=16
- conversion with --json and the requested SolidCraft 0.60.1 CLI.

Measured field: unavailable; the conversion did not run.
Before count: 16/39 (reported by the brief only).
After count: unavailable.

There is no evidence yet that cadmpeg's typed data disagrees semantically with
the projection. No claim about either representation's field kinds can be made.
The one-side semantic fix and a synthetic regression reproducing the measured
mismatch remain blocked on executing the measurement. The new synthetic test
covers refusal diagnostics only.

## Checks

Passed: cargo fmt --all --check; git diff --check;
python3 scripts/changelog.py check.

Still to run: the release build and private measurement above; targeted
dutchman-solidcraft tests (history::thin and the thin-output integration tests).
No Rust build or tests completed. All changes remain unstaged and uncommitted.

Buildq confirmed cancellation of the waiting job. Its waiting client did not
exit on cancellation, so it was interrupted and exited 130. No measurement
job remains running.

---

# Thin extrusions: typed record alone (thinwall-trust)

## Where the wrong projection came from

The row `history/thin.rs` compared against is the model-history extrude row
(`model.features`, read as `definition` by `history/extrude.rs::map`). For the
blocked feature (design `Extrude13`: three named `sketch_entity` curve picks, span
`between {start: amount(parameter), end: to_geometry(1 face)}`, thin `one_side`,
boolean join) that row cannot state the typed facts: its profile is a region or
whole-sketch reference, its extent a blind/through-all termination, its `op` a new body.
`design_history/ops.rs::extrude` (the only Dutchman-side builder of such rows from
the design layer) refuses exactly these inputs (more than one pick, any limit but
`at_origin`/`amount`/`through_all`), so a feature like this reaches the writer
only beside a reader-supplied model row, and `thin::map` only checked the typed
record against that row. Worse, after the check `extrude::map` kept reading the
row's `extent`, `op` and `direction`, so even an agreeing check built the SolidCraft
feature from the projection.

## What changed

`thin::map` no longer takes the model row. It reads the typed record alone
(profile curves, origin, direction, span, boolean, thickness) and returns a
model-shaped `definition` built from it; `extrude::map` maps that definition
through its ordinary path. Unsupported typed pieces are refused by name
("the typed thin extrusion's <field> is not supported yet").

- Span end `to_geometry` with exactly one face pick becomes a `to_face` termination
  with a `faces` selection: the same termination the non-thin path resolves through
  `faces::end_pick`. No new SolidCraft operation.
- A start `amount` becomes `offset_profile_plane` (behind the profile plane along the
  typed direction, the convention of `design_history/extent.rs`). A parameter keeps its
  name as the `start_offset` expression, and a parameter end amount keeps it as the
  `distance` expression, when the history writes that parameter.
- Boolean `apply` join/cut/intersect and `new_body` map as non-thin extrudes do (a
  join before any body still makes the first body).
- A start amount with an amount end is refused by name; the heights are not guessed.
- Left/right wall sides on open curves are still refused (no sign conversion guessed).

Checks: `cargo fmt --all` only; unit tests in `thin.rs` and the thin tests in
`tests/onshape.rs` run in CI. The wrong-sign risk of the start amount convention is
covered by the replay check, which compares the rebuilt body with the source.

---

# Default SolidCraft 0.60 integration

- Merged origin/main into the worktree, resolving documentation, translation, report, and UI fixture conflicts while retaining both sides' intent.
- Retained the 0.60 default, 0.64 newest known release, all existing writer gates, and the 0.18.2 floor.
- Corrected older-installation guidance to use the desktop selector's existing Match installed option.
- Runtime tests remain for CI; local runtime tests are prohibited by the lane brief.
- Changes remain for the commit wrapper; no commit or push was performed.
