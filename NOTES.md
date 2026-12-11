# Fusion combined Hole and Thread

Change: `crates/dutchman-solidcraft/src/history/mod.rs` only (the cleared exception).
`map_feature` returns the new `Mapped::Carried(reason)` for a native Thread operation whose
target is a Hole carrying a thread in the same design; the outcome loop records it as
`not_needed` with the reason "the hole carries this thread". Any other native Thread keeps
the existing refusal ("native is not mapped yet").

Matching (`thread_carried_by_hole`): the design record with the row's id must be a native
operation whose kind is `<codec>:Thread` (or the Thread type GUID); its `native_options`
`target` or `parent` must be the id of a design feature whose operation is `hole` with a
non-null `thread`. Names never match.

Unverified assumption: the pinned cadmpeg (5f5928f) writes no target/parent reference on a
native Thread in anything I could read; the option keys `target`/`parent` follow the brief.
If cadmpeg#3431 spells the reference differently, change only the key list in
`thread_carried_by_hole`.

Tests (unit, synthetic): carried by `target` and by `parent`; refused for a thread-less hole,
another target, a name instead of an id, no reference, a non-Thread kind; a lone Thread
row still refused through `map`. Checks: `cargo fmt -p dutchman-solidcraft` ran clean. No
cargo build/test (fleet host); CI runs the tests.
