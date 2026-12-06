# Slice 3: parameter reader

Done: add an internal design parameter reader, 529 changed Rust lines including tests and module registration. No converter calls it. The module permits dead code during the staged port. No setting, public documentation, changelog, report schema, conversion output, golden, or placement expectation changes.

Done: retain identities and owner IDs separately from display names; read source positions, cached values, canonical length/angle units, and original source text independently. Bind Parameter and Negated dimensions by identity. Validate quantity/unit compatibility and cap document counts, unit factors, names, and expression text. Each scope uses read_design_first and retains the complete legacy result and named reason when incomplete. Neutral expressions without original spelling, source reference tokens without spelling, assigned definitions, unsupported quantities/owners, and configuration overrides deliberately fall back.

Done: 12 synthetic parameter tests, including a comparison with the actual legacy contents reader, design-only reads with empty legacy data, cached values, expressions, Driven, Unset, Negated, units, owner/name collisions, duplicate identities/positions, missing facts, parameter-only scopes, scope separation, and bounds. No third-party or private CAD data added.

Done: LANE-PR-BODY.md and COMMIT_MSG.txt prepared. Changes remain unstaged and uncommitted.

## Validation

All cargo checks ran remotely through cl-buildq, with the complete requested batch. The final corrected job, 1796583402.047133-12b6c848, printed EXIT_CODES lib=0 contents=0 params=0 clippy=0 fmt=0 and buildq exit 0 (92 seconds).

| Check | Exit | Result |
| --- | --- | --- |
| cargo test --locked -j 3 -p dutchman-core -p dutchman-solidcraft --lib | 0 | Core: 716 passed; SolidCraft: 589 passed; zero failures |
| cargo test --locked -j 3 -p dutchman-core contents | 0 | 7 passed across test binaries (4 + 2 + 1); zero failures |
| cargo test --locked -j 3 -p dutchman-solidcraft params | 0 | 26 passed; zero failures |
| cargo clippy --locked -p dutchman-core -p dutchman-solidcraft --all-targets -- -D warnings | 0 | Passed |
| cargo fmt --all --check | 0 | Passed |
| git diff --check | 0 | Passed |

Logs and batch script: .lane/corrected-check.log and .lane/check.sh. Local formatting used rustfmt; no local builds or tests ran.

Earlier attempts: the initial worker could not access the ignored .lane script (exit 127); resubmission passed the script as command text. An intermediate snapshot passed every check. A later snapshot exposed one test-fixture ID mismatch (library command exit 101; contents/params/Clippy/fmt exits 0); the fixture was corrected and the complete batch reran successfully. Both earlier batches finished before this lane ended. Note that the shell batch prints each command's exit code; its outer exit alone does not prove all checks passed.

Still to test: full workspace CI and the external member/card regression gates. They were not run here; this internal reader does not switch any converter, and external gate manifests are not supplied. No required slice implementation remains blocked.
