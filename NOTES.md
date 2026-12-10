# Structural history tree nodes

Done:
- Project native design operations whose kind ends in `tree_node` (bare or codec-prefixed) as structural `tree_node` rows, rather than refused native recipes.
- Reuse SolidCraft's existing `Mapped::Nothing` handling: these rows are `not_needed`, count as mapped but not needing a target feature, and do not stop history or build geometry. Parameters continue to use the independent design parameter path.
- Guard history outcome creation so every non-mapped status has a nonempty reason; preserve existing specific reasons.
- Add synthetic core projection coverage for bare, Onshape, Fusion and FreeCAD namespaces. Update the SolidCraft regression to prove a structural node does not block, the next unsupported operation remains the blocker, subsequent operations remain blocked, and non-mapped rows all explain why.
- Update the JSON report documentation and add a History changelog fragment because mapped/needed counts and retained history change intentionally.

Reader-path review:
The graph and source show a format-neutral design-history projection feeding the SolidCraft mapper. Onshape's local variable reader emits `tree_node` with role equations. Native design kinds can carry codec prefixes (the shared synthetic design builder does this too). Fusion and other readers' structural nodes use the same shared path when represented as native `*:tree_node`; the fix deliberately does not exempt arbitrary native operations such as component insertion or unknown geometry recipes. Native cadmpeg reader internals are not present in this worktree; namespace tests verify the shared path, not decoding of actual native files. No private files were used.

Checks passed:
- cargo fmt --all --check
- python3 scripts/changelog.py check
- git diff --check

Tests pending GitHub CI:
- cargo test -p dutchman-core structural_native_nodes_project_without_a_refusal
- cargo test -p dutchman-solidcraft tree_nodes_build_nothing_and_block_nothing
Both were submitted through buildq and exited 2: public-code jobs must use draft GitHub CI. Logs are in .lane/tree-node-core-test.log and .lane/tree-node-solidcraft-test.log. No queued or running jobs remain. No compilation or Rust tests ran locally. CI should run the normal required checks as well.

All edits are left unstaged and uncommitted for the lane runner.
