PR: https://github.com/dutchman-cad/dutchman/pull/1509 (draft)

Proved: nothing built or run locally (no cargo); CI on the draft is the check.
Done: wire-body sketch parts take the sketches-only writer path; empty Solid Edge parts report ok with a note and write no file; `note` and `output.written` JSON fields; GUI card, batch line and journal handle the no-file result; docs and changelog.
Left: CI may need rustfmt/clippy or test-expectation fixes (cli.rs inspect test for the Fusion wire-body fixture was updated by reading, not running); empty-part rule covers Solid Edge parts only (`empty_native_part` in decode.rs lists the formats); no real-file check.
