# Sketch association investigation

## cadmpeg gap

Blocked at pinned cadmpeg revision `5f5928f`. The design vocabulary can express
patterns, but the F3D decoder does not populate it. In
`cadmpeg-codec-f3d/src/design_v11/sketch/relations.rs`, `measure` classifies
rectangular and circular patterns as `Measure::Nothing`; neither is mapped to
`SketchRelation::Pattern`. `operands` flattens rectangular rows and circular
seed/instance entities, and `native` deduplicates those operands. The resulting
`SketchConstraint<Planar>.relation = SketchRelation::Native` has no instance
boundaries, row indices, directions, spacing, or instance angles. Its scalar
values cannot recover these: these patterns measure nothing.

Required upstream fields (types in `cadmpeg-ir/src/design/ops/sketch.rs`):

- Populate `SketchConstraint<Planar>.relation` as
  `SketchRelation::Pattern(Box<SketchPattern<Planar>>)`, with `seeds:
  Vec<SketchEntityId>` and `instances: Vec<SketchPatternInstance<Planar>>`.
  Each instance must state its `index: InstanceIndex`, its `entities:
  Vec<SketchEntityId>` in seed order, and suppression where applicable.
- For rectangular relations, populate `SketchPattern.layout` as
  `SketchPatternLayout::Linear`, retaining each `SketchPatternAxis` direction
  (`Option<SketchPatternDirection<Planar>>`), `spacing: Spacing<Length>`, and
  run sides. These must state the source directions and distances, including
  parameter bindings. Flattened operands cannot distinguish the row/column
  layout or seed-to-instance correspondence.
- For circular relations, populate `SketchPatternLayout::Circular` with
  `center: Operand<Planar>`, `spacing: Spacing<Angle>`, and run sides, together
  with the indexed instances. Preserve the source instance angles; if they
  cannot be represented by this layout, the design vocabulary also needs an
  explicit per-instance angular placement. Entity positions are not a substitute
  for the stated angle or its parameter binding.

The legacy test adapter independently drops all three definitions into native
relations without operands: `tests/common/legacy_sketches.rs::constraint` reads
only `definition.entities` in its fallback, whereas projected copy uses
`source`/`result` and patterns use nested `pattern` data. Dutchman's projection
then drops native operands too in `design_history/sketch.rs::constraints`.
Fixing just these two adapters would mask the upstream pattern data loss for
real F3D inputs. Projected copy needs an ordered source/result binding (e.g.
two entity operands with an established codec-specific contract); the current
fixture adapter supplies neither. No geometry-based inference was added.

## Cause and expected tests

Compared the pre-switch `3f6081dc` constraint mapper: rectangular associations
use the recorded direction times spacing and row/column index; circular
associations use the recorded center and each instance angle. These cannot be
reconstructed from the current flattened native design relation. The supplied
CI log confirms the first projected-copy case fails with “constraints not
carried” and “native projected_copy”.

After the upstream fields are populated and both Dutchman adapters carry them,
`static_pattern_and_projected_copy_relations_map_to_point_and_radius_associations`
should pass unchanged: all three cases retain `pattern_radius`, rectangular
patterns retain offset `[10.0, 0.0]`, and circular patterns retain the center and
angle PI. Add direct design-layer coverage for multi-entity seeds and multiple
rows/columns so flattened operands cannot pass accidentally.

No Rust code or protected files changed. No cargo commands or tests run; this
lane requires CI testing. The named regression remains blocked, not fixed.
