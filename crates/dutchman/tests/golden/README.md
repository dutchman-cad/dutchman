# Text report goldens

`conversion-losses.txt` and `conversion-losses-verbose.txt` lock the existing
default and verbose loss text, including ordering, hidden informational notes,
sentence shortening, and the summary notice. `../report_text.rs` authors the
report for a synthetic two-body design in code; it uses no native file, decoder,
or installed SolidCraft. Only loss rendering is under test.

When intentionally changing report wording or ordering, review and edit these
files along with the test. Do not regenerate them merely to make a test pass.
