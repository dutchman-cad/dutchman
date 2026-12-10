# Completed batch review, round 2

Problem-file selection still uses batch_summary's existing classification. The batch
button now freezes only those rows into one review, showing each original file,
attachment size, exact report metadata, and privacy terms. No report is submitted
before Send. Source attachments use report_send::Prepared and submit, just as the
single-file Onshape attachment review does; the single-file flow remains available.
Onshape keeps its original .onshape-bundle archive.

Send starts background uploads and each row displays the actual transport result.
Unreadable sources fail with their reason; over-limit sources are identified for the
original-file DM/upload-link fallback. They never silently become summary-only sends.
The existing compressed bundle, complete multipart request and uncompressed source
limits apply. Logs stay local and public test permission is off.

Updated consent/selection tests, added a batch consent and oversized-source test,
and extended batch_summary_screenshots with the review before Send in both themes
and locales. Screenshot attachments are synthetic bytes. Updated the desktop and
guide sections, pending-English strings, and changelog.

No cargo, builds, tests, or screenshot rendering were run, as instructed. CI still
needs to compile, format, lint, run the GUI tests and render the screenshot case.
