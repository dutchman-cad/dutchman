# Fusion waiting hint screenshots

Rendered with Mesa lavapipe (`VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json`,
`WGPU_BACKEND=vulkan`) and a fresh HOME in buildq job
`1796434581.911788-be592c9a`. All images are 1280×800 landscape.

Visually inspected all four waiting-hint PNGs:

| Screenshot | Inspection |
| --- | --- |
| [.lane/out/shots/fusion-waiting-hint-english-day.png](.lane/out/shots/fusion-waiting-hint-english-day.png) | Full hint visible, three clean lines, no clipping. |
| [.lane/out/shots/fusion-waiting-hint-english-night.png](.lane/out/shots/fusion-waiting-hint-english-night.png) | Full hint visible and readable against the dark background, no clipping. |
| [.lane/out/shots/fusion-waiting-hint-german-day.png](.lane/out/shots/fusion-waiting-hint-german-day.png) | Full hint visible, three clean lines, no clipping. |
| [.lane/out/shots/fusion-waiting-hint-german-night.png](.lane/out/shots/fusion-waiting-hint-german-night.png) | Full hint visible and readable against the dark background, no clipping. |

Each window is titled “Export from Fusion” and shows a spinner beside
“Waiting for Fusion to take your export…”. Below it, the complete hint reads:

> Nothing yet? In Fusion, open Utilities > Add-Ins and check that the Dutchman exporter is running, and close any open Fusion dialog: the exporter cannot take a job while one is open.

The hint wraps after “Dutchman” and “take”, ending with “a job while one is open.”
Both “Stop” and “Stop waiting” are fully visible underneath. No layout fix was needed.

The existing screenshot fixture's `german` flag supplies German inventory/design
names; it does not select a German UI translation. Thus the hint text in both
German-fixture images is English too. No design names appear in this waiting state.

The new case lists the inventory, stops the fake exporter, then writes an export
job that is never taken. Its hint delay is zero; the production default remains
15 seconds. Before saving, the test checks the hint is present, the window is
exporting, and the fake exporter has taken zero export jobs.

## Checks

All Cargo commands ran through buildq. The combined job reported:

- `EXIT_FMT=0`: `cargo fmt --all -- --check`.
- `EXIT_CLIPPY=0`: `cargo clippy --locked -j 3 -p dutchman-gui --all-targets --features test-support -- -D warnings`.
- `EXIT_FUSION_EXPORT=0`: `cargo test --locked -j 3 -p dutchman-gui --lib fusion_export`; 73 passed, including the existing 15-second hint test.
- `EXIT_SCREENSHOTS=0`: `cargo test --locked -j 3 -p dutchman-gui --features test-support --test fusion_export fusion_export_screenshots -- --ignored --nocapture`; 1 passed, producing 20 PNGs including the four new waiting states.

Log: `.lane/waiting-shots-buildq-retry.log`. An initial job exited 127 because the
ignored `.lane` script was not copied to the worker; the successful replacement
passed the script inline. A separate buildq formatting check also exited 0.
No requested checks remain to run. PNGs and logs remain in ignored `.lane` storage.
