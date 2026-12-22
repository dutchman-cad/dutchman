# Inspect JSON golden

`../all/inspect_json.rs` creates a synthetic unit cube with cadmpeg's STEP encoder and
runs `dutchman inspect --json`. The golden preserves every emitted field. Only the
input's temporary path and the build version, commit, OS, and architecture values
are normalized, after their presence and types are checked.

To refresh after an intentional contract change, run the focused test with
`DUTCHMAN_UPDATE_GOLDEN=1` in the permitted test environment:

```sh
DUTCHMAN_UPDATE_GOLDEN=1 cargo test -p dutchman --test all inspect_json::
```

Review the diff and run again without the variable. The test also requires an
explicit field reference in `docs/json.md` for every emitted object key, recursively
including array entries. Production serialization and command behavior are unchanged.
