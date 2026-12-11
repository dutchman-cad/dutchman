# Legacy wire fixtures

Updated the synthetic native selection targets to the pinned cadmpeg `PickTarget::Native` shape (`{"kind":"native","value":{}}`). Updated the two sweep fixture profiles to qualified synthetic sketch and sketch-entity identities. Assertions and expected values are unchanged.

## Blocked: dress-up edge selections

At cadmpeg 5f5928f3, `crates/cadmpeg-ir/src/design/selection.rs` defines `PickTarget::Entity(TopoName)` and has no `Edge` target variant. The dress-up helper still emits `{"target":{"kind":"edge","value":"test:geometry:edge#1"}}`.

`blend_fixtures_name_whole_input_edges` in `legacy_dress_up.rs` explicitly asserts that exact obsolete target shape. Updating the shared helper to emit the current entity target would change the value this assertion expects. Per the brief, stopped this part rather than changing any assertion or expected value. The dress-up deserialize failure remains unresolved; completing it requires permission to revise that expectation while preserving whole-edge semantics.

## Validation

No cargo builds or tests run, as instructed. CI still needs to run the affected dutchman-solidcraft tests after the edge expectation conflict is resolved. `cargo fmt --all --check`, `python3 scripts/changelog.py check`, and `git diff --check` passed. Static diff review confirms that all assertions and expected values remain unchanged.
