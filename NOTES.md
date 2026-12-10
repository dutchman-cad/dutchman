# Oxford comma audit

Reviewed all 929 added/replacement lines from `git diff origin/main -- . ':!scripts' ':!Cargo.lock'` (96 files), including English strings, comments, documentation, translation source text, tests, and surrounding code. Non-English/code-only lines were checked for accidental prose edits too.

The extraction and numbered review ledger are in `.lane/changed-lines.json`, `.lane/changed-lines.txt`, and `.lane/review-ledger.tsv`. Scratch files are ignored and are not part of the proposed change.

Counts on those reviewed lines:

- 852 existing or newly added serial-comma occurrences kept (`, and` / `, or`). This occurrence count includes commas already present before the branch; it is not a count of new insertions.
- 73 commas undone: 57 in two-item phrases or compound list items, 13 between coordinated clauses/actions, 2 in product/UI wording, and 1 in a quoted declaration.
- No command syntax needed a comma reversal.
- Removed gratuitous additions of “both” and “either” used to avoid lint matches; retained serial commas where the outer list actually contains three or more items.
- 58 exact path/text allowlist entries remain, including the two original exceptions. Every entry has a reason and quotes text still present in its file.

Production strings and matching test expectations were reviewed together, including the plugin description. The quoted desktop feature-count example again matches the production wording. Fusion's Scripts and Add-Ins dialog and the Review and send report button retain their actual names.

Validation completed:

- `python3 scripts/check-oxford-comma.py`: 0 missing commas.
- `python3 -m unittest discover -s scripts/tests -p 'test_check_oxford_comma.py' -v`: all 4 tests pass.
- `python3 scripts/changelog.py check`: passes.
- `git diff --check`: passes.

Rust tests remain for GitHub CI; Cargo builds/tests are prohibited on this machine. No buildq job was started. Changes are left unstaged and uncommitted for the draft workflow.
