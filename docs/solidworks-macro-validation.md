# SolidWorks rebuild macro volunteer checks

The experimental macro writer remains off by default. This developer checklist covers
its blind cut extrusions, its symmetric, two-sided and through-all extrusion ends, its
sketches on the XZ and YZ origin planes, and its revolves; it does not enable a new public
output option.
The writer accepts boss and cut extrusions of all closed sketch regions, on the XY, XZ or
YZ origin plane (offset and custom sketch planes remain not supported yet): one-sided
blind, symmetric blind (measured by total distance), and two-sided blind whose first side
follows the sketch normal. Cuts may also run through all: one way, both ways, or through
all with a blind second side. A cut requires an earlier solid. Selected regions,
through-all bosses, taper, offsets, and up-to-face ends remain not supported yet. Revolves
of all closed sketch regions may make the first solid, join, or cut, through a full turn or
symmetric about the sketch plane, about a line that lies in the sketch plane (a model-space
line or a line of the sketch) and that the profile does not cross. One-sided partial turns,
two-sided revolves, both surface and thin revolves and revolves of open curves or faces remain
not supported yet. Other feature families and partial-history body fallback remain future
work.

The plain-text macros in `crates/dutchman-solidworks/tests/golden/` are synthetic,
authored in Rust tests, with no SolidWorks input file or vendor code. Their text tests
check generation without SolidWorks. Runtime geometry is **unverified** until volunteers
run them; no SolidWorks installation is available to the authors.

In SolidWorks, set a default part template, then run each `.swb` using Tools > Macro > Run.
If that SolidWorks version cannot run text macros directly, paste the text into a new VBA
macro module and report that extra step. Record SolidWorks version, whether the macro
finishes, volume in mm³ from Mass Properties, and the created feature count (exclude the
template's origin and planes). Check each feature remains editable.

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
