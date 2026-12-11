# Legacy wire fixtures

Updated the synthetic native selection targets to the pinned cadmpeg `PickTarget::Native` shape (`{"kind":"native","value":{}}`). Updated the two sweep fixture profiles to qualified synthetic sketch and sketch-entity identities. Assertions and expected values are unchanged.

## Blocked: dress-up edge selections

At cadmpeg 5f5928f3, `PickTarget` has Entity and Native targets, but no Edge target variant. The dress-up helper still emits `{"target":{"kind":"edge","value":"test:geometry:edge#1"}}`.

The follow-up brief permits changing `blend_fixtures_name_whole_input_edges`. After indexing this worktree and tracing the production path, the remaining blocker is production support, not that assertion:

- `crates/dutchman-core/src/design_history/ops.rs:845` (`blend_edges`, called by `blend` for fillets and chamfers) accepts named input picks only when each pick contains exactly one field, `target`, and that target has kind `edge` with a string ID. Native and Entity targets are rejected before input-topology membership is checked. Adding `resolved` or a witness also fails that exact-field check.
- The bridge then emits a legacy historical selection with the input state's ID and selected edge IDs. `crates/dutchman-solidcraft/src/history/blend.rs:826` (`historical`) consumes that state and its stored edge geometry. It does not resolve design-layer Native or Bounded targets on the bridge's behalf.
- `dress_up_rows_deserialize_as_current_cadmpeg_operations` requires typed Fillet and Chamfer deserialization. Keeping the obsolete edge target fails that requirement; changing it to Native or Entity fails the production bridge and would change the downstream output/loss assertions that must remain unchanged.

No helper-only target shape satisfies both paths in this checkout. Per the brief's stop condition, left the helper and every assertion unchanged. Completing the dress-up conversion requires a production `blend_edges` change to resolve a supported typed target against its own input topology; that is outside this test-only brief. Removed `changelog.d/1583-legacy-wire.md` as requested.

## Validation

No cargo builds or tests run, as instructed. CI still needs to run the affected dutchman-solidcraft tests after the production bridge supports typed edge targets. The earlier native-selection and sweep-profile fixes remain intact. Static diff review confirms that all assertions and expected values remain unchanged.

Follow-up checks passed: `cargo fmt --all --check`, `python3 scripts/changelog.py check`, and `git diff --check`. No runtime tests were run.
