# Report first-stop signatures

Done: desktop consent preparation derives a short converted-with-problem signature
from the conversion report's first dropped loss code, otherwise its first blocked
history feature kind. Stage and upstream use report attribution; history defaults
to map and missing upstream to dutchman. No subjects, messages, reasons, names,
paths, source IDs, or ordinals are read. Unsafe or oversized diagnostic tokens
fall back to the generic signature. The fixed f3d namespace is permitted; other
numeric tokens are rejected. Converted-report consent wording still appears for
both signature forms, and converted reports still use their separate bundle folder.

Done: synthetic unit coverage for history, cadmpeg, SolidCraft, no stop, unsafe
tokens, first-stop ordering, and signature recognition. Desktop privacy docs,
JSON signature docs, and a Desktop app changelog fragment are updated.

Validation: cargo fmt --all, scripts/changelog.py check, and git diff --check pass.
Targeted cargo test -p dutchman converted_problem was requested through buildq;
buildq refused it under its public-code CI policy. No test job remains running.
Still to run in draft CI: the targeted unit tests, GUI checks, and normal CI checks.
Changes are intentionally uncommitted for the lane runner.
