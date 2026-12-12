# Assem1 pin regression

## History and assembly routing

Design `joint` and `rigid_group` features now project as `assembly_joint` rows,
which the part mapper delegates to the assembly mapper without stopping body
history. Export's joint reader skips known body operations in mixed timelines.
An unread individual joint now contributes an assembly refusal instead of
silently discarding the scope's entire joint prefix.

Incomplete: rigid-group member mapping is still not supported. The export reader
emits an explicit assembly refusal for the group. This does not restore main's
rigid-group behavior. In origin/main's `assembly.rs`, `joints_in_timeline_order`
binds a group feature to its first joint and orders additional member joints
(ids ending `m<N>`) immediately afterward. The current design reader has no
rigid-group branch or member-frame reader. The pinned dependency's rigid-group
representation needs inspection before implementing that mapping safely.

## Spatial sketches

`design_history/spatial.rs::entity_row` requires
`design.spatial_sketch_entities[].construction` to be a JSON boolean, including
an explicit false for profile geometry. Missing or null produces the reported
refusal. Planar entities have a separate fallback; assuming that fallback for
spatial entities would guess their role, so the refusal is retained.

Not verified: whether cadmpeg 5f5928f3348de97b74fa18ac789db7a1385a3fad
provides this state under another field. The supplied diagnostic files contain
loss summaries and final history rows, not spatial entity records or the pinned
schema. The field needed downstream is an explicit construction/profile state
for every spatial entity. This is a request for evidence, not a confirmed
cadmpeg omission.

## Native kinds

Blocked: the supplied `assem1-after-design-losses.json` contains deduplicated
code/detail pairs without feature identity. `assem1-after-rows.json` contains
only kind/status/reason and ends at blocked prefixes. Neither lists the 39
native operation identities or their Fusion kinds, so a reliable kind inventory
cannot be extracted from these files.

Dutchman does read the native kind: `Rows::operation_feature` takes
`definition.operation.value.kind` and retains it as the projected native
operation name. The generic refusal text does not include that kind. A decoded
design dump containing `design.features` is needed to distinguish the actual
Fusion kinds and determine whether any include usable operands.

## Validation

Added synthetic JSON design tests for joint/group rows between body features
and for export's mixed timeline joint/refusal output. Existing expectations
were not edited. Only formatting and lightweight static checks were run; no
cargo build or tests ran on fleet. CI still needs to compile and execute the
new tests. Assem1 conversion was not rerun.
