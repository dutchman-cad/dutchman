# Attached plate projection

## cadmpeg gap

Blocked at cadmpeg revision `5f5928f3348de97b74fa18ac789db7a1385a3fad`.
No production code or test expectations were changed.

The design IR in `crates/cadmpeg-ir/src/design/ops/sheet_metal.rs`
has no attached-plate variant. `SheetMetalKind::Wall` states `profile:
ProfileRef`, `thickness: Option<Dimension<PositiveLength>>`, and `side:
Option<NormalSide>`, but has no attachment selection. The missing operand is
an attached plate's `attachment: SetSelection`: named whole edges at this
feature's input evaluation (including all selected edges), alongside its
profile, thickness and normal side. A separate attached-plate variant or an
explicit wall attachment operand must state that relationship.

The paired joining bend also needs `plate: FeatureId`, `attachment:
SetSelection`, and `inside_radius: Dimension<PositiveLength>`, plus typed
relief and transition operands retaining the source's form and dimensions
(relief width, depth, minimum remnant and seam gap; transition radius).
`SheetMetalKind::Bend` instead describes existing sheet bent along a line;
it has no plate identity or attachment correspondence. `Connect` joins
faces and likewise does not state this plate identity and edge relationship.
These are required semantics, not a substitution of a line bend or a guess
from final geometry. Exact upstream field names may differ, but the typed
relationship must survive design decoding and serialization.

`Operation::Native` in `design/feature.rs` offers only a codec-qualified
kind, `NativeOptions`, and source settings; it does not establish these
semantics. In Dutchman's synthetic fixture adapter,
`tests/common/legacy.rs::operation` has no attached-plate or paired-bend
case, and `legacy_sweeps.rs::operation` supplies neither. Both fall through
to `common::native_operation`, which writes `test:sheet_metal_attached_plate`
or `test:sheet_metal_bend` with empty native options and source settings.
There is therefore no carried attachment or bend payload for projection to
recover. Encoding invented operands into native options would introduce a
new private contract rather than use a stated cadmpeg design operand.

## Cause and comparison

Compared the pre-switch `3f6081dc` sheet writer and the current sheet writer.
`history/sheet.rs::attached_plate` still requires the plate attachment,
profile and thickness, finds the bend whose `plate` equals this feature's
ID, and reads its inside radius. It proves the input edges and rectangular
profile before emitting one flange and consuming the bend. The failure is
upstream of that writer: `design_history/ops.rs` refuses native operations
because the source states only its own kind. `design_history/mod.rs` already
explains the missing attached-plate and bend correspondence.

## Tests and follow-up

Inspected the unchanged full assertions in
`crates/dutchman-solidcraft/tests/history.rs`. After cadmpeg supplies the
operands and the adapter/projection carries them, these should flip:

- `an_attached_plate_and_its_bend_become_one_edge_flange`: four rebuilt
  features, one flange, original edge, 20 mm height and 2 mm radius.
- `a_plate_attached_along_two_edges_is_one_flange_on_both`: four rebuilt
  features and one flange on both original edges.
- `an_attached_plate_that_is_not_a_plain_edge_flange_is_refused`: preserve
  the rectangle and bend-end geometry refusal reasons.

Also retain `a_plate_starting_at_the_outer_face_is_the_same_edge_flange`
and the polygon attached-plate coverage. No golden or assertion changes.

No cargo builds or tests ran, per lane instructions; CI must run the
history tests after the upstream operand gap is filled. Source inspection
and `git diff --check` are the only checks for this notes-only change.
The external CI log was not read because the standing rule forbids searches
outside this worktree; the full assertions were read from the local tests.
