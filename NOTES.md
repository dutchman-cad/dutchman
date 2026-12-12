# Issue #863 findings

Implemented scripts/stored_frame_positions.py and five synthetic tests. This accepts a
conversion report plus explicit world body-centre measurements and an independent reference;
it does not yet extract centres directly from SolidCraft geometry or STEP. Those exports and
body/occurrence correspondence must be supplied by the investigator.

Evidence: corpus/placements/README.md states the 300ZL golden is Dutchman 0.2.5 output
checked by eye and requires independent source evidence. Its 367 entries are occurrence
origins, not body centres. No 300ZLT golden or STEP fixture is checked in. Therefore it cannot
prove the 11 + 14 fallback occurrences. None has been proved or disproved here. Keep every
allowance unchanged; no expectation changes were made.

Accounting: crates/dutchman-core/src/assembly/poses.rs identifies /stored-frame-occurrence,
marks its part unplaced and reports Identity placement assumptions. Conversion has no
independent comparison data, so adding stored_frame_proven would assert unsupported evidence.

One batched conversion job was attempted:
buildq run --detach dutchman /var/home/ray/builds/worktrees/dm-863-stored-frame --work --max-runtime 2h -- bash .lane/compare-railcore.sh
Buildq refused with exit 2: public code must use draft GitHub CI; jobs are restricted to
private-input work, history, or final pre-ready gates CI cannot run. No job remains running.

Remaining verification:
1. On an authorized worker, set DUTCHMAN_BIN to a released converter and RAILCORE_INPUT_DIR
to the public fixtures directory. Run the single batched .lane/compare-railcore.sh (local,
ignored script). It converts both gate.yml pinned models, preserves reports/designs and
exports diagnostic origins under .lane/railcore. Keep scratch and logs under .lane.
2. Obtain independently exported assembly STEP or equivalent body-centre measurements.
Record source hash, license, export method, coordinate frame and exact occurrence/body mapping.
Use evaluated SolidCraft geometry for candidate world bounding-box centres, not identity origins.
3. Write JSON in the documented schema for all report unplaced occurrences, run the checker,
and retain its per-occurrence output. Investigate unmatched/displaced bodies. Only shrink
allowances if conversion-time accounting can identify the proven occurrences consistently;
otherwise keep the gate honest. Conversion-time proof input is not currently implemented.

Validation: PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts/tests
-p test_stored_frame_positions.py -v: five tests passed. No cargo run. Real RailCore comparison
is blocked by missing independent reference/measurement exports and buildq refusal.
