# SolidWorks rebuild macro volunteer checks

The experimental macro writer remains off by default. No one has run its macros in
SolidWorks yet, so every result helps, including a macro that stops.

There are two sets. Start with the first; the second is for whoever wants to check more.

1. **Five ready-made macros** in [`solidworks-macros/`](solidworks-macros/). Each writes a
   result file and compares the part with the design by itself.
2. **Sixteen test macros** in `crates/dutchman-solidworks/tests/golden/`. They write
   a result file too, but fifteen of them do not know the finished shape, so you compare the
   values with the tables below.

## First: the five ready-made macros

Run them in this order. If `block.swb` stops, the others will most likely stop for the same
reason, so report that one first.

| Macro | What it checks | Volume (mm³) | Result file |
| --- | --- | --- | --- |
| `block.swb` | A sketch and one extrusion | 4800.0000 | `block.swb-result.json` |
| `revolve.swb` | A full turn around an axis | 942.4778 | `revolve.swb-result.json` |
| `hole.swb` | A hole through a block | 11717.2567 | `hole.swb-result.json` |
| `fillet.swb` | Rounded edges | 11922.7433 | `fillet.swb-result.json` |
| `pattern.swb` | A pin repeated in a circle | 12376.9911 | `pattern.swb-result.json` |

1. Download the whole `solidworks-macros` folder. Each macro needs the `.step` file that its
   third line names, in the same folder.
2. In SolidWorks, set a default part template (Tools > Options > Default Templates). Without
   one, the macro stops with a run-time error and writes no result file.
3. Choose Tools > Macro > Run and pick `block.swb`.
4. Read the message. It says whether the history was rebuilt and whether volume, area, and
   box match the design.
5. Send the result file, your SolidWorks version, and the text of any error. Look through the
   file for names you don't want to share first.

[The folder's own page](solidworks-macros/README.md) also lists the areas, sizes, and face
counts, and what to do if a macro does not start.

### The result file

The file is written beside the macro. Its name is the macro's whole file name, with its
ending, plus `-result.json`. A macro pasted into a new VBA macro and saved as `block.swp`
therefore writes `block.swp-result.json`.

It is in the form `dutchman.rebuild-result/1`: the design's name, `script_id` (SHA-256 of the
macro without its `DUTCHMAN_SCRIPT_ID` line), every step with its id, name, outcome, and
reason, whether the finished shape was brought in, the measured volume, area, box, center of
mass, body count, and face count, and the number of dropped constraints. The macro writes no
other file and reads only the STEP file. If the folder cannot be written to, no file appears
and the message still does.

### When a step fails

In these five macros, the history ends at the first step that fails while the macro runs, or
that the writer could not write. The macro then brings in the finished shape from the STEP
file beside it and names the step. The partial bodies are deleted or
hidden only after the STEP bodies are in the part; if the file cannot be read, the macro
says so and keeps them.

After each step the design has measures for, the macro compares the body count, the volume
(within 1e-6, relative), and the box (within 0.001 mm), and treats a difference as that
step failing.

## Then: the test macros

The plain-text macros in `crates/dutchman-solidworks/tests/golden/` are synthetic,
authored in Rust tests, with no SolidWorks input file or vendor code. Their text tests
check generation without SolidWorks. Runtime geometry is **unverified** until volunteers
run them; no SolidWorks installation is available to the authors.

Each one writes a result file as described above: `pad.swb` writes `pad.swb-result.json`.
Only `partial.swb` brings in a finished shape. The other fifteen have none: they do not
compare their result, and say nothing when they finish, except for a count of dropped
relations or dimensions if there are any. If a step fails, they stop with a message that
says why, keep the features before it, and write the file. Without a default part template,
they stop with a message and write no file.

In SolidWorks, set a default part template, then run each `.swb` using Tools > Macro > Run.
If that SolidWorks version cannot run text macros directly, paste the text into a new VBA
macro module and report that extra step. Record SolidWorks version, whether the macro
finishes, the volume in mm³ (`volume_mm3` in the result file, or Mass Properties), and the
created feature count (exclude the template's origin and planes). Check each feature remains
editable.

| Macro | Expected volume (mm³) | Created features |
| --- | --- | --- |
| `pad.swb` | 20π ≈ 62.831853 | 2: sketch, boss |
| `slot.swb` | 1920 + 192π ≈ 2523.185789 | 3: sketch, two bosses |
| `pockets.swb` | 1920 + 188π ≈ 2510.619419 | 6: two sketches, two bosses, two cuts |
| `extents.swb` | 2000 − 2π ≈ 1993.716815 | 10: five sketches, two bosses, three cuts |
| `planes.swb` | 1240 | 6: three sketches, two bosses, one cut |
| `revolve.swb` | 145π ≈ 455.530935 | 6: three sketches, two revolved bosses, one revolved cut |

The slot is a 20 × 8 mm rectangle with radius-4 semicircular ends, extending from
Z = −2 to +10 mm. The pockets use a radius-1 circle at the origin on XY. The first cut
removes 3π mm³ toward +Z, and the second removes π mm³ toward −Z. Inspect sections to
confirm their endpoints at Z = +3 and −1 mm. This also checks the cut API's direction
convention: `IFeatureManager::FeatureCut3` reverses its default into-plane direction for
the positive profile normal. Lengths passed to the public API are meters; sketch XY
maps to the template's Front plane.

After each cut, expect volumes 1920 + 189π and 1920 + 188π mm³ respectively. Allow
0.001 mm³ numerical tolerance. Report measured values and the first failing feature,
including any message, rather than only pass/fail. FeatureCut3's automatic feature scope
is used only for the single-body subset; assemblies and multiple bodies remain refused.

`extents.swb` checks the other end conditions, each feature on its own sketch:

| Feature | Sketch on XY | Expected span | Volume after it (mm³) |
| --- | --- | --- | --- |
| Block, symmetric 10 mm | 20 × 10 mm rectangle centered at the origin | Z −5 to +5 | 2000 |
| Boss, 8 mm plus 7 mm second side | radius 2 at (5, 0) | Z −7 to +8 | 2000 + 20π |
| Hole, through all both ways | radius 1 at (−5, 0) | whole block | 2000 + 10π |
| Notch, through all toward −Z | radius 1 at (0, −3) | Z −5 to 0 | 2000 + 5π |
| Groove, through all toward +Z, 2 mm second side | radius 1 at (0, 3) | Z −2 to +5 | 2000 − 2π |

These rely on assumptions the authors could not check in SolidWorks; report any
mismatch against them:

- End condition values 0 (blind), 1 (through all) and 6 (mid plane).
- A mid-plane end takes the total depth, split evenly about the sketch plane.
- With both directions on, direction 2 runs opposite direction 1, and the cut helper's
  reversal for the positive normal applies to direction 1 only.
- A symmetric through-all cut is written as through all in both directions.

`planes.swb` checks sketches on the other origin planes, with lengths in mm:

| Feature | Sketch | Expected result | Volume after it (mm³) |
| --- | --- | --- | --- |
| Block, 6 mm | XY (Front): rectangle X 0 to 20, Y 0 to 10 | box X 0 to 20, Y 0 to 10, Z 0 to 6 | 1200 |
| Boss, 15 mm | XZ (Top): rectangle X 2 to 6, Z 2 to 5 | prism X 2 to 6, Y 0 to 15, Z 2 to 5; part box Y 0 to 15 | 1260 |
| Notch, cut 5 mm | YZ (Right): rectangle Y 8 to 12, Z 1 to 3 | removes X 0 to 5, Y 8 to 10, Z 1 to 3 | 1240 |

A boss outside Y 0 to 15 or Z 2 to 5 means the Top plane's axes or normal differ from the
assumptions below. A volume of 1260 after the notch means the cut ran toward −X or the
Right plane's axes differ.

These plane assumptions are unverified too:

- A new part's first three reference planes are Front, Top, and Right, in that order; the
  macro picks them by order, not by name.
- On the Top plane, sketch x is model +X and sketch y is model −Z; its normal is +Y.
- On the Right plane, sketch x is model −Z and sketch y is model +Y; its normal is +X. The
  macro writes a point at model (Y, Z) as sketch (−Z, Y).
- `SketchManager` create calls take sketch-space coordinates on every plane.
- Extrusion and cut directions follow the plane normal the same way as on the Front plane.

`revolve.swb` checks revolves, with lengths in mm:

| Feature | Sketch | Expected result | Volume after it (mm³) |
| --- | --- | --- | --- |
| Tube, full turn about model Y | XY (Front): rectangle X 2 to 6, Y 0 to 4 | tube, radius 2 to 6, Y 0 to 4 | 128π |
| Boss, full turn about model Y, joined | YZ (Right): rectangle Y 4 to 7, Z 0 to 3 | disc, radius 3, Y 4 to 7 | 155π |
| Groove, cut, 90° symmetric about its own construction line on model Y | XY (Front): rectangle X 4 to 6, Y 1 to 3, and a construction line (0, 0) to (0, 4) | removes radius 4 to 6, Y 1 to 3, from 45° toward −Z to 45° toward +Z about +X | 145π |

The macro draws each axis as a construction line in its sketch: a model-space axis after
the profile, and a sketch line in place of that line. The Tube and Boss sketches each get
their own copy of the Y axis. A groove centered anywhere but +X means the symmetric angle
was not split evenly about the sketch plane.

These revolve assumptions are unverified too:

- `IFeatureManager::FeatureRevolve2` takes its angles in radians, end condition 0 (blind)
  for one direction and 6 (mid plane) for a symmetric revolve, and a mid-plane angle is
  the total angle.
- The axis is the sketch's construction line, selected with mark 16 next to the selected
  sketch; a construction line serves as the revolve axis like a centerline does.
- The sketch segment object stays valid for selection after the sketch is closed.
- A cut revolve with merge off still removes material from the single body.

## Further steps

| Macro | Expected volume (mm³) | Created features |
| --- | --- | --- |
| `solids.swb` | 800 + 12π + 16π/3 + 3π² ≈ 884.063086 | 8: four sketches, two bosses, two revolved bosses |
| `relations.swb` | 1000 | 2: sketch, boss |
| `ends.swb` | ≈ 765.775286 | 9: five sketches, two bosses, two cuts |
| `turns.swb` | 88π/3 ≈ 92.153385 | 4: two sketches, one revolved boss, one revolved cut |
| `blends.swb` | 1000 − 5(1 − π/4) − 2.5 ≈ 996.426991 | 4: sketch, boss, fillet, chamfer |
| `shell.swb` | 424 | 3: sketch, boss, shell |
| `draft.swb` | 1000 − 125 tan 2° ≈ 995.634904 | 3: sketch, boss, draft |
| `combine.swb` | 800 + 16π ≈ 850.265482 | 5: two sketches, two bosses, combine |
| `holes.swb` | 4000 − 123.75π ≈ 3611.227909 | 9: three sketches, one boss, two cuts, two patterns, mirror |
| `partial.swb` | 800, after importing its STEP file | 2 before the imported body |

Construction planes, 3D sketches, and construction axes the macros add are not counted.
`draft.swb` may measure 1004.365096 if the draft turns the other way; report which.
`partial.swb` stops at a step the writer does not write; put a STEP file of a
20 × 10 × 4 mm box beside it under the name its second comment line gives.

Calls these macros use whose arguments the authors could not check are **unverified**;
report any mismatch against them:

- First to settle: `FeatureExtrusion2` and `FeatureCut3`, which every extrusion and cut
  uses.
- `IFace2.Normal` as the outward normal that settles which way a sketch-point hole drills,
  and drawing and cutting such a hole the other way (check that a plate pulled up from the
  holes' sketch gets them).
- A reference plane through three 3D sketch points (`InsertRefPlane` with coincident
  constraints), and `ISketch::ModelToSketchTransform` for points on it.
- The relation names passed to `SketchAddConstraints`, dimensions from `AddDimension2`,
  `AddHorizontalDimension2`, and `AddVerticalDimension2`, and global variables and links
  through `IEquationMgr::Add2`, with `mm` and `deg` units.
- Draft flags in `FeatureExtrusion2` and `FeatureCut3`, end condition 4 with the face at
  mark 1, and the reverse direction of a partial `FeatureRevolve2`.
- That one `EditUndo2` takes back one relation, and at most two take back a dimension and
  its value.
- `InsertMultiFaceDraft`, `InsertCombineFeature`, renaming a body, `InsertAxis2`,
  `IRefAxis::GetRefAxisParams`, the flip arguments of the pattern calls, and
  `InsertMirrorFeature` across a made plane.
- `GetCurrentMacroPathName`, `LoadFile4`, `CreateFeatureFromBody3`,
  `InsertDeleteBody2`, `IMassProperty2::SurfaceArea` and `CenterOfMass`, and
  `IBody2::GetExtremePoint`.

## What the writer covers

The writer accepts sketches on origin, offset, and custom planes, with their relations,
dimensions, and parameters as global variables; extrusions of all or selected closed
regions (blind, symmetric, two-sided, through-all cuts, taper, start offsets, and up to a
face); revolves through a full turn, symmetric, one way, or two ways; boxes, cylinders,
spheres, tori, and combined bodies; constant fillets, equal-distance chamfers, shells,
and neutral-plane drafts; plain, drilled, counterbored, and countersunk holes written as
cuts; rectangular and circular patterns; and mirrors. Faces that hold sketches, thread
geometry, variable fillets, other chamfer forms, thin extrusions, chosen extrude targets,
shells that open tangent faces, path patterns, lofts, sweeps, and other feature families
remain not supported yet. A refusal names the feature, and the setting where one setting
is the reason.

Some saved settings change what is written. "All" profiles fill a loop inside another, so
only outer boundaries are drawn for the feature; "drawn material" keeps every contour. A
through-all cut goes to the side its saved distance points. A chamfer or fillet with
tangent chain off keeps to the picked edges. The design moves a hole's start along its axis
onto the first face; the macro does not, so it stops where the saved start is on no face.
For holes at sketch points, the design uses the side that has material, whatever the saved
direction says. The macro reads that side from the flat face at each start while it runs, and
stops where a start has material on both sides or on neither, or where the holes of one step
would drill opposite ways. Outlines that share a side are extruded as one outline; branching
sketches with arcs are not supported yet. A pattern reads back which way SolidWorks made its axis and turns itself to match.

A relation or dimension that SolidWorks refuses, or that moves the sketch, is undone and
counted; it never stops the macro. Relations are still written for every sketch that has
them, which is acceptable while this output is off by default. Macros for sketches without
constraints contain none of this code.
