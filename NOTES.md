# cadmpeg main CI repair notes

Baseline: Dutchman 93bc0258, cadmpeg 20300339a80bef2ee27ba434fdd87b041b53fa6c.
Round 7 remains incomplete. Do not treat this patch as clearing CI.

1. Input topologies — unfinished. The adapter still writes the removed
   `design.input_topologies`. An attempted evaluation translator is retained only
   in ignored `.lane/legacy_states-attempt.rs`, not connected to tests: it cannot
   yet preserve face adjacency without supplied surface geometry, multibody
   ownership, or intentionally inconsistent samples. A complete fixture repair
   must supply those records explicitly and preserve negative-test behavior.
2. Short identities — partially fixed. The near/opposite edge labels now use
   qualified identities consistently in fixture selections, samples and edits.
   Other short labels (including lower and face labels) still need qualification.
3. Native features — partially diagnosed. The fixture adapter refuses from_face
   origins and to_face terminations. It now expresses those as typed Faces origins
   and ToGeometry limits, with a typed-schema regression test. The production
   projector also refuses these: `design_history/ops.rs` accepts only profile-plane
   and offset origins; `design_history/extent.rs` accepts only amount/through-all
   limits. Those projection paths remain to implement. Block, Hole, Ring, Modify,
   Copies and Sheet wall remain unresolved.
4. Assertions and round trips — unfinished. The prior commit repaired container
   ordering and transform numeric serialization. Assembly sketch ownership and
   visibility, appearances, joint offsets and mirrored history still require fixes.
5. Plugin wasm clock — deliberately skipped, as requested; handled upstream.

No expectations changed. Only synthetic test data was edited.

Checks: cargo fmt --all and git diff --check passed. The targeted typed face
extent test was submitted through buildq, which refused it under the public-code
CI policy and instructed using draft GitHub CI. No Rust tests or builds ran.
History and assembly tests, round trips on 0.18.2, core projection checks, and the
remaining failure groups still need CI validation after implementation.
