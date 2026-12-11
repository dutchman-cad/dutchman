# Report missing first

Implemented shared presentation classification, body ordering, desktop and HTML collapsed
Developer details groups, and text/CLI count summaries. JSON fields and entries are unchanged.
Synthetic tests cover shared desktop presentation, CLI listing, text log, HTML cards, ID
classification and JSON preservation. Extended plain_notes_screenshots with missing/open
bodies and internal IDs, including collapsed/expanded assertions.

PR must carry the needs-screenshots label. Run plain_notes_screenshots through screenshots.yml
and attach Day/Night images. The lane runner creates the draft after this lane ends; no PR
exists yet to label here.

Validation: cargo fmt --all --check, git diff --check, scripts/changelog.py check,
and scripts/check-test-accept.py pass. Rust tests and GPU screenshots were
not run: this fleet lane permits no cargo except fmt. CI should run dutchman json and present
tests, CLI/batch tests, dutchman-web report tests, and the GUI screenshot test above.
