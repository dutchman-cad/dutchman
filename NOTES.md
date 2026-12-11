# Fusion combined Hole and Thread

Blocked by the brief's reserved-file rule. No implementation files were changed.

The design-layer projection dispatches operations in
`crates/dutchman-core/src/design_history/mod.rs` (`Plan::feature`) and currently
refuses native operations through `ops::project`. A reference-based recognition
step could be added outside the reserved files, but completing the requested
`not_needed` outcome with the reason “the hole carries this thread” requires
changing `crates/dutchman-solidcraft/src/history/mod.rs`, which the brief reserves
for another session:

- `map_feature` currently refuses native projected rows with `projection_reason`
  and otherwise refuses native Thread rows. It needs to recognize the narrowly
  proven carried-thread case without accepting a lone Thread.
- The mapping outcome loop emits `FeatureStatus::NotNeeded` with no reason for
  `Mapped::Nothing`; the existing reason-bearing `Mapped::Consumed` case is
  specific to sheet-metal plates. The carried-thread case needs its own reason.

Reusing a tree-node or empty-body operation would misrepresent a Thread and would
still lose the requested reason. No such workaround was added.

To resume, coordinate permission to change the reserved SolidCraft history
module. Then verify the pinned cadmpeg native Thread target/parent reference
representation, match that reference to a Hole carrying a thread in the same
design, and preserve refusal when that evidence is absent. Add synthetic tests
for the carried pair, a lone Thread, a different target, and matching names with
nonmatching references. Add the user changelog fragment with the implementation.

Acceptance status: implementation, synthetic tests, and changelog are blocked by
the reserved-file restriction; these notes and the commit-message handoff are
done. No cargo, builds, or tests were run, as instructed. No native input files
were read or added. All implementation validation remains to be run after the
blocker is resolved.
