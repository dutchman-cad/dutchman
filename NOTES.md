# Native selection refusal preservation

All existing negative-test expectations are unchanged. No tests were run in this lane, as requested; CI must confirm the fixes below.

- `a_native_face_deletion_is_refused_for_its_selection`: the adapter already emits a typed native pick. The body projector now names native face picks as well as native body picks, preserving `a native face reference is not supported yet`.
- `holes_refuse_unproven_faces_and_unsupported_geometry`: the adapter now encodes native face limits as typed native picks and face offsets as translated design limits. The hole projector retains unresolved faces and offsets for the existing mapper refusals (`its face has no resolved geometry` and `a hole that ends offset from a face is not mapped yet`). Other cases retain their expectations.
- `native_threads_and_exit_treatments_are_refused`: native thread construction now carries major diameter, pitch, blind thread length, modeled state and drill point in typed hole operands. The projector refuses geometric thread specifications with the existing native-thread reason. Exit chamfers use the typed bore far_chamfer field, which the projector already passes to the mapper's exit-treatment refusal.
- `a_loft_rail_of_edges_is_refused`: an empty legacy edge rail now encodes an unread typed selection with a native source label identifying the topological-edge rail. The loft projector preserves its exact named refusal instead of dropping the whole operation.

Production unit tests cover native face picks, unresolved/offset hole limits, native thread geometry, exit chamfers and unread edge rails. No fixtures or golden expectations changed.

Validation passed: cargo fmt --all, git diff --check and python3 scripts/changelog.py check. Pending CI: dutchman-core projector unit tests and dutchman-solidcraft history tests, especially the four tests listed above. No buildq jobs were submitted.
