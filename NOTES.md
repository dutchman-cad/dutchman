# sw7-shape: root-cause clusters (49 tests, crates/dutchman-solidcraft/tests/history.rs)

Grouped by script from the first panic text and the source line of each panic.

| # | Cluster | Tests | Cause | Action |
|---|---------|-------|-------|--------|
| 1 | `design.features` / `design.evaluations` "out of id order" | 9 (13240 x3, 4684 x3, 10698, 21351, 26051) | The test adapter `common/legacy.rs::from_value` states design arenas in timeline (ordinal) order; the document requires every arena sorted by id. | FIXED once, in the adapter: on that refusal it sorts the named arena by identity and retries. Expected to flip: all 9 (and likely other parts' tests that go through `legacy::from_str`). |
| 2 | `design_user_parameter` identities invalid | 1 (11626) | `synthetic:parameter#N` and `synthetic:parameters` are two-segment ids; the grammar needs `<ns>:<kind>:<name>#<n>`. | FIXED in the fixture (`synthetic:design:parameter#N`, scope `synthetic:design:product-definition#parameters`). |
| 3 | `Option::unwrap()` on a missing feature/array in the mapped document (`find(|f| f["type"]==..)`, `features[1]["profiles"]`, ...) | 23 | The mapper refuses or drops the feature, so the output lacks it. Root cause is in mapping/refusal logic, not the test shape. | Not changed: needs a run to see each refusal reason; no cargo here. Belongs with sw7-map. |
| 4 | Assertions on refusal reasons / `Check` outcome | 8 (18179, 18847, 18955, 19588, 21858, 23312, 14376, 26838) | Mapping behaviour/wording changed. | Not changed (sw7-map). |
| 5 | Adapter wire-form drift, one test each | 7: `span` field `codec` (13602), unknown variant `native` in sketch entity (2229), `sketch_profiles` variant (27106), `kind` in resolved end (207), direction not unit length (11788), flattened hole face unproven (4572), checks fail on helix tool body (3059), "verification turned off" (3770) | Each fixture states a form the design layer no longer reads; they are separate, not shared. | Not changed; need a run per test to see the exact form. |

Expectation edits: none. Nothing was run (no cargo on this host); `cargo fmt --check` is clean.
