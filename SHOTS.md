# Onshape link screenshots

The single requested buildq job completed on XPS. Screenshot capture failed before rendering
because the test typed into an unfocused text field. Both UI tests now click the accessible
“From a link” text field before typing, following the existing GUI test pattern.

No `out/shots/onshape-root-day.png` or `out/shots/onshape-root-night.png` was produced.
Message visibility and clipping therefore remain unverified. The duplicate visible “Link address”
label has been removed in code; the field uses the existing row label's ID in both layouts.

Verification results before the final test focus correction:

- Formatting: EXIT_FMT=0.
- Clippy, both crates, all targets, test support: EXIT_CLIPPY=0.
- GUI library tests: EXIT_LIB=101; 388 passed, one failed, one ignored.
- Link integration tests: EXIT_GUI=101; one failed, one ignored.
- Screenshot test: EXIT_SHOTS=101; failed before rendering.
- Changelog: EXIT_CHANGELOG=0.

The worker rebuilt the workspace dutchman crate and successfully compiled both test targets.
The parser feedback test referencing LINK_HELP passed. No feature gate, alternate dependency,
or test-local shadowing exists in the inspected source. The previous E0425 was not reproduced
after the source change and rebuild; its original cause is not established.

Pending: rerun the corrected library/link tests and screenshot capture, then inspect both PNGs
for the complete feedback message, clipping, and the single visible row label. No second job
was submitted because the brief explicitly requests ONE buildq job.
