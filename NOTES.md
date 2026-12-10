# Completed batch review

The classifier is in crates/dutchman-gui/src/batch_summary.rs. It reads the existing
JSON Report fields: ok, losses.level, losses.subject/code, verification.status,
mode, and the shared present::incomplete completeness/placement policy.
Non-Info geometry/history losses, verification differences, flattening, partial history,
and failed conversions count as problems. Appearance and annotation losses are notes.
A perfect result requires history mode and verified shape, with at most Info losses.
Unknown/unverified results stay in their detailed cards, without a perfect claim.

Screenshot case: batch_summary_screenshots, 1280x800, English and German locales,
light and dark. Synthetic bracket, housing, handle, and cover names cover all groups.
German strings follow the pending-English catalog convention.

Private reporting reuses Action::Private and dm_dutchy, with one batch confirmation.
The existing route is manual Discord attachment, not a file upload API. Per-file
results mean steps opened, not delivery. Multiple calls open the same private DM and
copy each report message in turn; the clipboard retains the last message. Actual
attachment/delivery remains manual. An automatic batch uploader is not available in
the existing path, so automatic delivery cannot be claimed or tested here.

Cargo and GUI rendering were not run in this lane, as instructed. CI must compile,
format, test classification and consent selection, and render the screenshot case.
