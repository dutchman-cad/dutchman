# Oxford comma audit

- Broad discovery scan: 1,446 candidate phrases (including ordinary clauses and paired terms).
- Final lint against the original tracked text: 756 missing-comma candidates found.
- Final lint against the edited text: 0 remaining; all 756 candidates fixed or reworded to make paired terms explicit.
- Allowlisted: 0. The reason-bearing JSON allowlist is reserved for quoted third-party text.
- Added one English list helper with And/Or coverage for empty, single, two-item, and longer lists. Reused it for supported formats, drop-zone text, board summaries, resource warnings, hole reports, and truncated report lists.
- German list punctuation stays in its translation template. Updated translation source references for changed English catalog text.
- Updated the formats generator and both generated Markdown blocks. Added README parity to the existing CLI formats test.
- CI runs the prose check in the existing lint job, including docs-only changes.
- The regex is intentionally a prose heuristic: it recognizes short list items and excludes clause words. Longer and unusually punctuated lists still need editorial review.

## Validation

Passed: four focused Python lint regression tests; serial-comma check (zero hits); changelog check; cargo fmt; git diff --check.

Pending CI: Rust helper tests, affected CLI/GUI/core/writer tests, generated-table runtime parity, and normal CI checks. No cargo build or tests ran on fleet, per lane instructions. The generated Markdown wording was synchronized from generator changes without executing the binary here.

Changes remain unstaged and uncommitted.
