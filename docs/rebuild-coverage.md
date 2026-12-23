# Rebuild coverage

This table shows which history steps come back editable when a design is written as a script
for another program: a FreeCAD macro, a Fusion script, or a SolidWorks macro. The Fusion and
SolidWorks outputs and `.sc` input are not complete, and are off by default.

**There are no numbers here yet.** None have been published.

## Make the public designs

The design set is synthetic. A script writes it, so no design file is stored in the repository.

```sh
python3 scripts/rebuild-coverage-designs.py --out designs --solidcraft-cli path/to/solidcraft-cli
```

It writes one design for each step kind and its main forms, plus a few parts that mix several
kinds. Each volume is worked out in the script and compared with SolidCraft's measurement, and so
is the center of mass where a wrong rebuild could keep the same volume, area, and box. A design
that differs is removed and reported, and the command exits with 1. `--jobs` builds up to 4
designs at once, and `--only NAME` rebuilds one.

The modeled thread (`thread-modeled`) has no closed form. The script only checks that its volume
is near that of a plain rod of the thread's pitch diameter, so this design is not proven by hand.
The spline design is a symmetric one whose area can be worked out exactly. A split face changes
only the face count, so no measurement shows where the split went.

The folder also gets `expected.json`: the volume, area, box, center of mass, body count, and face
count of each design. `compare_faces` marks the designs where the face count of a run is compared
too. Other designs are not compared by face count, because programs split faces differently.

## Measure

```sh
python3 scripts/rebuild-coverage.py --dutchman path/to/dutchman --designs designs --out coverage
```

| Option | Meaning |
| --- | --- |
| `--designs DIR` | A folder of public designs, searched with its subfolders. Repeatable. |
| `--targets LIST` | `freecad`, `fusion`, `solidworks`, or several with commas. Default: all. |
| `--jobs N` | Conversions at once, 1 to 8. Default: 4. |
| `--timeout SECONDS` | Limit for each conversion. Everything it started is ended at the limit. Default: 600. |
| `--results DIR` | Result files from real runs (below). |
| `--solidcraft-cli PATH` | Exports the finished shapes, and measures originals that have no `expected.json`. Default: the one on `PATH`. |

The script turns on the settings that enable the unfinished outputs, for its own conversions
only. It writes `rebuild-coverage.md` and `rebuild-coverage.json`, and keeps each script under
`scripts/<target>/<design>/` in the `--out` folder. Run those scripts for the results below.
`rebuild-coverage.json` gives each script's path, `script_sha256`, and `script_id`.

In the reports, designs are named relative to the folders given. Where a message holds one of
those folders (or the folder of a program given), it is replaced with `<folder>`. Other paths in
a message are left as they are, so only measure public designs, and read the report before
sharing it. Ctrl-C ends the running conversions and writes no report.

## Read the table

For a `.sc` design, the steps are counted from the design itself, so a step the conversion
report does not mention is still counted. Suppressed steps are not counted. A design that cannot
be read is listed at the top of the report: its steps are not counted from the design, and none
of them counts as written. For other formats, the steps come from the report, so a conversion
that fails or is refused adds no steps to the table, only to the design counts.

A report row is paired with a step by its row id, or by component, name, and kind. When more
than one row could be a step, the step takes the worst of their outcomes.

Each step has one outcome for each target:

| Outcome | Meaning |
| --- | --- |
| Rebuilt and matching | A real run rebuilt it, and the volume, area, and box match the original. This is the only outcome that proves a step is editable. |
| Rebuilt, does not match | A real run rebuilt it, but the shape differs. |
| Written, not run | It is in the script, and no one has run the script. It is not counted as editable. |
| Written, not in the final shape | It is in the script, but the history is partial or a run stopped (or the conversion is incomplete, or the step only reapplies to a finished body), so editing it may not change the result. |
| Not rebuilt (finished shape) | The history stops at or before this step. The design comes in as its finished shape where one is available. |
| Refused | The converter declined the whole design and said why. |
| Failed | The conversion crashed, ran out of time, or gave no report. |
| Not needed | The target needs no step for it. |
| Left out | The converter left it out. |
| Not reported | The design has the step, but the report does not mention it. |

The counts are cautious. One stopped step moves every other written step of that design to
"Written, not in the final shape". A kind that only appears beside an unsupported kind can
therefore look worse than it is, never better.

The Targets table counts designs and steps. The Step kinds and Variants tables split the steps.
"What did not come back" lists each step or design that was refused, failed, stopped, differs,
or was not reported, with the reason.

## Run the FreeCAD macros

`scripts/freecad-batch.py` runs each macro in its own FreeCAD, without its window, and writes a
result file for it. Measure once to write the macros, run them, and measure again with the
results:

```sh
python3 scripts/freecad-batch.py coverage/scripts/freecad --out freecad-results
python3 scripts/rebuild-coverage.py --dutchman path/to/dutchman --designs designs --out coverage \
    --results freecad-results
```

| Option | Meaning |
| --- | --- |
| `--out DIR` | Where the result files and `summary.md` go. Default: `freecad-results` inside the folder of macros. |
| `--freecad PATH` | FreeCAD's command line program. The default is `FREECAD_CMD`, then `FreeCADCmd` on `PATH`, the macOS application, and the Flatpak. `FREECAD_CMD` and this option also take `flatpak run --command=FreeCADCmd org.freecad.FreeCAD`. |
| `--jobs N` | FreeCAD processes at once, 1 to 4. Default: 1. |
| `--timeout SECONDS` | Limit for each macro. Everything it started is ended at the limit. Default: 300. |

A macro runs unchanged, so `script_sha256` names exactly the file that ran. FreeCAD is tried once
first; when it cannot run a macro at all, nothing is written.

A step is `rebuilt` only when two things hold. The macro's own function for it finished, and the
finished document still holds its object in working order: FreeCAD does not mark it as failed, and
its shape is valid (sketches need no shape).
A macro cannot be followed when FreeCAD crashes or runs out of time. The reason then starts with
"cannot tell", and no step counts. `finished_shape` is `true` when the document shows the
embedded STEP instead of the rebuilt body. The measurements are read from the shapes the finished
document shows.

For a box, a cylinder, or a hole placed by position, the macro adds a sketch that the design does
not have. It is not listed; when it fails, the step it was made for fails.

To go on after a stopped run, start it again: a macro whose result file is there is skipped, and
one that changed runs again. A result that records a crash or a time limit also counts as there,
so delete the file to try that macro again. Ctrl-C ends the running FreeCAD processes, and a file
named `stop` in the folder of macros ends the run before the next macro.

## Results from real runs

The Fusion script and the SolidWorks macro are to write a result file. For FreeCAD macros,
`scripts/freecad-batch.py` writes them (below). Put the files in the `--results` folder:

```json
{
  "schema": "dutchman.rebuild-result/1",
  "target": "fusion",
  "design": "box-new",
  "script_id": "<64 hex digits>",
  "steps": [{"id": 1, "name": "Block", "outcome": "rebuilt", "reason": null}],
  "finished_shape": false,
  "volume_mm3": 12000.0,
  "area_mm2": 3800.0,
  "bbox_mm": [[-20, -15, 0], [20, 15, 10]],
  "center_mm": [0, 0, 5],
  "bodies": 1,
  "faces": 6
}
```

All of these fields are required. A run that could not measure the shape, such as one that
crashed, gives `null` for the measurements. `notes` (a list of text), `error` (why a run did not
finish), `kept_as_numbers`, and `dropped_constraints` (counts) are optional and are not read
here.

- `target` is `freecad`, `fusion`, or `solidworks`.
- `design` is the design's file name without its extension, or its path relative to the designs
  folder where two share a name. Two results for one design and target, under either name, are
  both ignored.
- `script_id` is the SHA-256 of the generated script with its own id line left out. The script
  holds it on a line containing `DUTCHMAN_SCRIPT_ID`. It must match the script this measurement
  wrote. A FreeCAD macro has no such line, so whoever runs it gives `script_sha256`, the SHA-256
  of the whole file.
- `steps` lists every step in the script exactly once, in order. `id` is the row id in the design,
  and `outcome` is `rebuilt`, `failed`, or `not_run`. For formats other than `.sc`, steps are
  paired by name, and only names that appear once.
- `finished_shape` is `true` when the finished shape was brought in.
- The measurements come from the target program, never from expected values. `bodies` counts
  solids.

A result proves nothing, and no step of its design counts as matching, when `finished_shape` is
`true`, a step is missing, repeated, or unknown, any step is not `rebuilt`, the script id is
wrong, or a measurement is missing.

Volume and area must agree within a relative 1e-6, each side of the box and the center of mass
within 0.001 mm, and the body count exactly. The face count is compared only for designs that
`expected.json` marks. The values compared with are the original's, from `expected.json` or
SolidCraft, never values taken from the script.

A report's own verification, such as FreeCAD's `verified`, is not counted: it does not compare
everything listed here.
