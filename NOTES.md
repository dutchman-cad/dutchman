# Own-kind failure lane

Input: the 30 assigned rows in sw3-own-kind.tsv from Windows CI at 6c88ba19.
Grouping was computed with Python before edits; the normalized feature-label
counts are saved in .lane/own-kind-groups.txt. All 30 first failures say
“the source states only its own kind”; that is the adapter fallback, not proof
that the original feature lacked typed operands.

| First stopped feature | Rows | Change or remaining work |
| --- | ---: | --- |
| Hole | 7 | Retain unchanged typed definitions when another row changes. Encode unresolved entry forms as native recess operands of typed holes; project those as unresolved forms. Encode offset-from-face ends as typed geometric limits. Remaining hole subcases require CI. |
| Face extrude | 4 | Accept the feature_input annotation during extrude encoding; the evaluated states continue through the existing state adapter. Retain unchanged typed definitions. Requires CI to verify membership and original refusal reasons. |
| Block | 4 | Encode sheet outputs rather than replacing surface extrudes with native operations; accept feature_input annotations; retain unchanged definitions. Region picks still use legacy_sketches' boundary translation. Requires CI. |
| Plate | 4 | Remains: legacy attached-plate/bend correspondence is explicitly unsupported in the current sheet projector. Requires typed attachment/bend operand correspondence and evaluated state evidence, not an expectation change. |
| Copies | 2 | Definition retention avoids collateral loss; mixed seed encoding and generated/historical seed subcases still need diagnosis and CI. |
| Base1 | 1 | Remains: intentional native feature and prefix classification. Preserve its real refusal reason. |
| Vendor step | 1 | Remains: intentional native feature; older assertion requests “not mapped yet” instead of its current specific reason. No expectation changed. |
| Offset datum | 1 | Remains: legacy datum without its reference; do not invent a plane. |
| Base sketch | 1 | Remains: unresolved sketch carrier needs typed identity/ownership correspondence. |
| Ball | 1 | Remains: signed coil construction needs typed helix correspondence. |
| Sheet wall | 1 | Remains: typed hem form/direction correspondence. |
| Ring | 1 | Sheet output encoding addresses surface revolve fallback; requires CI. |
| Profile | 1 | Sheet output encoding addresses surface solid fixture fallback; requires CI. |
| Modify | 1 | Definition retention prevents collateral loss; unresolved thread-family operands still need correspondence. |

No expectations, placement goldens, version gates, or native decoding changed.
The native recess still refuses conversion: only its hole identity and its
unresolved entry form survive projection, allowing the existing hole mapper to
explain the refusal. Default output for supported holes is unchanged.

Shared helper changes are confined to tests/common/legacy.rs: per-feature
unchanged-definition retention, sheet output bodies, the feature_input annotation,
unresolved hole heads, and face-offset hole ends. The sole production change is
native bore-head projection in dutchman-core/src/design_history/hole.rs.

Added regression coverage for unchanged typed definitions after neighbour edits,
sheet output encoding, and native recess projection. No tests were run, per the
lane instruction. These changes are unverified until CI runs. The remaining
correspondences above are not claimed fixed; no machine or buildq job is running.

Completed checks: cargo fmt --all and cargo fmt --all --check (exit 0),
git diff --check (exit 0), python3 scripts/changelog.py check (exit 0).
Still to run in CI: the 30 assigned failures, the added regression tests,
and the required workspace checks. No compilation or test execution occurred here.
