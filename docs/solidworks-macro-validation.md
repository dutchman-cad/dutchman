# SolidWorks rebuild macro volunteer checks

The experimental macro writer remains off by default. This developer checklist covers
its blind cut extrusions and its symmetric, two-sided and through-all extrusion ends; it
does not enable a new public output option.
The writer accepts boss and cut extrusions of all closed sketch regions, on XY: one-sided
blind, symmetric blind (measured by total distance), and two-sided blind whose first side
follows the sketch normal. Cuts may also run through all: one way, both ways, or through
all with a blind second side. A cut requires an earlier solid. Selected regions,
through-all bosses, taper, offsets and up-to-face ends remain not supported yet. Other
feature families and partial-history body fallback remain future work.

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
