# cadmpeg main CI repair notes

Baseline: Dutchman 93bc0258, cadmpeg 20300339a80bef2ee27ba434fdd87b041b53fa6c.
This change is a partial repair, not acceptance of the complete migration.
The three supplied logs were processed into failure extracts under `.lane/`;
the Ubuntu log contains 299 distinct panic locations (including repeated attempts).

1. Input topologies — unresolved. `legacy_sweeps::spatial_arenas` writes the removed
   `design.input_topologies` field. Current cadmpeg stores complete topology in
   `design.evaluations` state deltas. Dutchman's `design_history::states::input_topology`
   resolves the evaluation at the position before the feature and samples it.
   The old fixture rows contain sampled edges and faces, not complete topology records;
   renaming the field or dropping it would lose the selections these tests exercise.
   Fixtures still need complete synthetic evaluation states, including historical geometry.
2. Schema — partially repaired. Spatial `point_distance` now becomes `distance`, with
   its parameter dimension retained. Mirror patterns now supply a normalized in-plane
   `x_axis` perpendicular to their plane normal. Short selection identities such as
   `near` remain unresolved; both selections and historical state records need matching
   fully qualified identities. Other missing-axis cases have not been verified.
3. Native feature regressions — unresolved. The dispatcher already covers primitives,
   holes, patterns, body edits, and sheet metal. Both the adapter's fallback to native
   and the projector's refusal path need further per-feature diagnosis. No fallback was
   relaxed to silently accept unsupported operands.
4. Assertions, None unwraps, and JSON nulls — partially repaired. Container enums store
   their identity at `value.id`; the generic arena sorter previously checked only `id`,
   leaving assembly containers out of order. Added a mixed-container regression test.
   Typed point-to-point fixture coordinates now use floating-point numbers, including
   the origin and translated point. This fixes the fixture producer; expectations are
   unchanged. Remaining assembly, CLI narrowing, preflight, and history assertions
   require further investigation and execution.
5. Plugin host — unresolved upstream dependency. Pinned cadmpeg-core's
   `parallelism::Schedule::ordered` unconditionally calls `std::time::Instant::now()`
   before checking whether workers are needed. This is a wasm-unsafe path even for
   a single worker and is a candidate for the observed trap. It needs an upstream
   wasm serial path (before clock access) and a pin update, followed by the component
   test. The read-only dependency checkout was not edited. A symbolized backtrace is
   still needed to confirm this call site is the one reached by design_copy_paste.f3d.
6. Round trips — partially repaired. Container ordering and the typed transform
   fixture are addressed above. Assembly sketch ownership/visibility, sibling and
   wire-edge appearances, joint offset snaps, and mirrored history remain unresolved.

No expectation changes were made. Public regression data added here is synthetic.

Validation: cargo fmt --all completed successfully; git diff --check passed.
No build or Rust tests ran on fleet, as instructed. Targeted dutchman-core ir_wire
and dutchman-solidcraft history/assembly tests, the 0.18.2 round trips, and the wasm
component host test remain to run through CI or buildq. The complete brief remains
unfinished; this patch must not be treated as clearing the baseline failures.
