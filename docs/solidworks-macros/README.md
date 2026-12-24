# Ready-made SolidWorks macros

Five small parts, each as a SolidWorks macro that rebuilds it step by step. You need
SolidWorks and this folder, and nothing else. The parts are synthetic.

**No one has run these in SolidWorks yet.** The output is experimental and off by default in
Dutchman. A macro that stops is a useful result: the first line that fails tells us what to fix.

## Run one

1. Download this whole folder. Each macro reads the `.step` file named in its third line, so
   keep the two together. Use a folder of its own, without your name in the path.
2. In SolidWorks, set a default part template (Tools > Options > Default Templates).
3. Choose Tools > Macro > Run, and pick a `.swb` file. Start with `block.swb`.
4. A message says whether the part was rebuilt, and gives its volume and area.
5. Compare with the table. The feature tree should show the steps, not one imported body.

| Macro | Part | Volume (mm³) | Area (mm²) | Size (mm) | Faces |
| --- | --- | --- | --- | --- | --- |
| `block.swb` | Rectangle, extruded 12 mm | 4800.0000 | 1760.0000 | 20 × 20 × 12 | 6 |
| `revolve.swb` | Section turned a full circle | 942.4778 | 848.2300 | 20 × 20 × 4 | 4 |
| `hole.swb` | Block with a hole through it | 11717.2567 | 3931.9469 | 40 × 30 × 10 | 7 |
| `fillet.swb` | Block with rounded edges | 11922.7433 | 3733.0442 | 40 × 30 × 10 | 10 |
| `pattern.swb` | Block with a pin, repeated in a circle | 12376.9911 | 4176.9911 | 40 × 30 × 16 | 16 |

These are the original parts' own measurements. If `block.swb` stops, the others will most
likely stop for the same reason, so report that one first.

If a macro does not start, or opens as one long line, copy its text from the file's page on
GitHub, paste it into a new VBA macro (Tools > Macro > New), save that macro in this folder,
and run it. Please mention that extra step.

## Report

Each macro writes a result file beside itself, named after the whole macro file:
`block.swb` writes `block.swb-result.json`. It says which steps were rebuilt, why
one failed, and what SolidWorks measured. Send that file with:

- your SolidWorks version, and
- the exact text of any error, and the line it stops at.

Before you share the file, look through it for folder names and your user name.

[The validation page](../solidworks-macro-validation.md) lists what a real run has to settle.
