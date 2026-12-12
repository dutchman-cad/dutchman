# sw805-joints

Inspected cadmpeg-ir at 5f5928f3348de97b74fa18ac789db7a1385a3fad.

## Design homes

- `src/design/ops/shared.rs`: `Joint` has two `JointConnector`s, `JointKind`, alignment, native options and source settings. `Place.constraints` also contains joints (`src/design/ops/assembly.rs`).
- `JointKind` directly types Distance, Angle, Parallel, Perpendicular, Concentric, Coincident, Insert, Tangent, PointOnAxis and Coupling. These are not `JointMotion` variants. Coupling types include Gear, Belt, RackPinion and Screw. `JointKind::Native(NonBlankString)` preserves an untyped kind name.
- `JointKind::Motion` has `JointOffset`, optional motion axes, independent `AxisLimits::Rotation` and `AxisLimits::Translation`, and drives. Bounds have independent optional min/max dimensions. Distance and Angle have their own bounds.
- Connector constructions have resolved frames and input selections. Occurrence selection contexts contain ordered paths. Attachment transforms can be composed into the connector's resolved frame; the export view must retain path steps even when a writer refuses nested operands.
- Rigid motion leaves no free axes: `validate/design/ops/assembly.rs::check_joint` rejects its axis limits. Limits stored on a fixed joint have no design effect and are preserved as dimensioned `source_settings` under `dutchman:angular_limits_minimum` etc., following CADIR Rule N(b). The exporter reconstructs them for the existing fixed-limit diagnostic.

## Changes

The shared synthetic translator emits relations in `JointKind`, linear bounds in translation limits, cylindrical distance in axial motion offset, composed connector attachment frames, and complete occurrence paths. A legacy tangent row with only frames lacks the picked contact surface required by the typed Tangent connector contract, so its family uses a Native name rather than inventing a surface.

The design export reader projects these families and independent bounds back to the existing assembly wire view used by FreeCAD. The narrower rollout reader and its refusal tests remain separate. FreeCAD's existing macro mapping and refusal messages are unchanged; no tests/common adapter files or existing test expectations were edited.

## Validation

- `cargo fmt --all`: passed.
- `git diff --check`: passed.
- No builds or tests run: this brief prohibits cargo other than fmt.
- Added a synthetic export-reader regression for cylindrical distance, independent one-sided angular/linear bounds, and a typed distance relation.
- Still required in CI: compilation/clippy, the new regression, the three named FreeCAD regressions, and related core/FreeCAD tests. Runtime results are unverified.
