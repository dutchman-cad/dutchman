# STEP silent-loss reporting

Ported only 656b7045 onto the lane's current main. The excluded parent 741d4c33
is not included: no coedge reordering, sense correction, coincident-vertex
normalization, or omitted-face reporting was brought over. Export planning still
receives the original model IR.

Closed-shell edge-use diagnostics inspect the STEP text after writing. Endpoint
diagnostics inspect a read-only IR wire value. The former repair result is replaced
by a count-only helper, so the endpoint reporting has no dependency on topology
repair. Both original reporting tests are retained; the endpoint test now checks
the count directly and still checks that the synthetic input remains unchanged.
An additional synthetic incomplete-cube regression checks the write-stage Degraded
message and compares the restatement against the existing export plan's output.

Updated docs/guide.md, docs/json.md, and a Reports changelog fragment. There are no
new JSON fields; the counts use existing loss detail strings.

Validation:
- cargo fmt --all, then cargo fmt --all --check: passed.
- python3 scripts/changelog.py check: passed.
- python3 scripts/check-test-accept.py: passed.
- git diff --check: passed.
- python3 scripts/check-version-gates.py --base HEAD: blocked by DNS failure
  while fetching release metadata (Temporary failure in name resolution).
- Compilation, Clippy, and Rust tests: not run, as the brief forbids cargo except
  fmt. CI must run the dutchman-solidcraft STEP tests, including the new synthetic
  incomplete-cube regression, and the required repository checks.

Changes are left unstaged for the lane runner to commit and publish as a draft.
