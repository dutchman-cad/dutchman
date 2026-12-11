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
