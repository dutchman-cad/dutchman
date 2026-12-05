# Fusion waiting hint and drop-zone screenshots

Re-rendered through buildq job `1796435628.326634-cd1f0c8b` with Mesa lavapipe,
Vulkan, test-support, and a fresh HOME. Images are 1280×800.

Visually inspected:
- [.lane/out/shots/fusion-waiting-hint-english-day.png](.lane/out/shots/fusion-waiting-hint-english-day.png)
- [.lane/out/shots/fusion-waiting-hint-english-night.png](.lane/out/shots/fusion-waiting-hint-english-night.png)

Both show the full FusionBulkExport hint in three lines with no clipping.
The drop-zone list is small, weak text and wraps cleanly into two lines,
after “STEP,”, in both themes. The complete generated text is:

> Fusion, Inventor, SolidWorks, FreeCAD, CATIA, Creo, NX, Creo View, Alibre Design, Rhino, ACIS, STEP, Onshape, IGES, OpenSCAD, Circuit board, Creo or NX, AutoCAD or Inventor, AutoCAD and Solid Edge

The Formats menu uses every entry in `Format::ALL`, including recognized-only
formats, with no experimental/hidden filter. The drop zone uses those same
entries and deduplicates `family()` in registry order. This line does not use
i18n, so its conjunction remains English.

## Checks

Log: `.lane/drop-zone-buildq.log`.

- `EXIT_CLIPPY=0`: requested GUI all-targets Clippy with test-support.
- `EXIT_LIB=0`: GUI library tests, 388 passed, 1 ignored, including the new family coverage test.
- `EXIT_SCREENSHOTS=0`: ignored fusion_export_screenshots test, 1 passed.
- `EXIT_CHANGELOG=0`: changelog check.
- Initial `EXIT_FMT=1` requested label reflow; applied the exact suggested formatting.
  Final formatting recheck: `EXIT_FMT=0`, buildq job
  `1796436435.950226-f209f78c`, log `.lane/drop-zone-fmt.log`.

All Cargo checks ran through buildq. Screenshots and logs remain under ignored
`.lane/`. Existing FusionBulkExport edits were preserved.
