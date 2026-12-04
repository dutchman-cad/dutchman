# SolidWorks rebuild macro volunteer checks

The experimental macro writer remains off by default. This developer checklist covers
its new blind cut extrusion family; it does not enable a new public output option.
The writer accepts one-sided, positive-depth blind boss and cut extrusions of all closed
sketch regions, on XY. A cut requires an earlier solid. Selected regions, through-all,
taper, offsets, symmetric and two-sided extents remain not supported yet. Other feature
families and partial-history body fallback remain future work.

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
