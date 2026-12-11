# Fusion blend default audit

Pinned cadmpeg: `1dab55aa135a966d1ba5b6417237de71568fa1d7`.

| Blend | Exact option key | Accepted default | Other decoded values |
| --- | --- | --- | --- |
| Fillet | `rolling_ball_corner` | boolean `true` (rolling-ball corner) | `false` |
| Chamfer | `corner_type` | string `"chamfer"` | `"miter"`, `"blend"` |

Evidence in `crates/cadmpeg-codec-f3d/src/`:

- `records/feature/fillet_set.rs` names the boolean; `design/decode/scopes/fillet_set.rs` writes `rolling_ball == 1`. Ordinary synthetic fillet sets use `true`.
- `records/feature/chamfer_set.rs` serializes the snake-case enum (`chamfer`, `miter`, `blend`); `design/feature_project/chamfer.rs` explicitly treats `Chamfer` as the ordinary corner and reports other treatments as unresolved.
- `design/feature_project.rs` retains set JSON under `fillet:sets` and `chamfer:sets` in source properties. Fillet/chamfer definitions do not currently emit `native_options` or `source_settings`.

These are all matching option keys in the pinned blend records. There are no
named keep-edge, overflow, setback, miter or vertex options with established
defaults. Vertex operands are geometry, not default-valued options. Do not invent
aliases such as `cornerType`, coerce booleans, or accept arbitrary false flags.
The arena guard allows only the exact defaults above for the corresponding blend
kind; unfamiliar stated options still refuse by key. Existing group/law checks
are unchanged. This audit does not introduce new source-properties checks that
would change existing conversions.

Validation: Rust formatting and changelog validation locally; Rust tests deferred
to CI per the lane brief (no cargo except fmt).
