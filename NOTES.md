# SolidWorks placement diagnosis

## Finding

All seventeen selected conversions have the same cause for their apparent pose
change: Dutchman's deliberate Y-up to Z-up format convention. The saved
SolidCraft root occurrence contains +90 degrees about X, without translation
or scale. In source-to-output coordinates this is `(x, y, z) -> (x, -z, y)`;
the inverse for a STEP comparison is `(x, y, z) -> (x, z, -y)`.

This is a coordinate-system choice in Dutchman, not evidence of a decoded
configuration, sketch-plane, unit, or part-origin error. No cadmpeg record or
field discrepancy has been established, so no reader change is requested.

## Trace

`dutchman-core/src/lib.rs::read_bytes` records
`up_axis::for_format(format, up_axis::from_file(&model))`. The pinned reader
has no recorded axis field consumed by `from_file`; `for_format` supplies
`Y / FormatConvention` for SolidWorks parts and assemblies.
`SolidCraftWriter::oriented` resolves automatic orientation from that report.
`document::import_design` and `history_design` apply `STAND_UP_Y_TO_Z` to
the root occurrence. SolidCraft serializes that matrix column-major.
`placement::STAND_UP_Y_TO_Z` is the row-major equivalent.

The saved replay options select automatic orientation in these cases, and
all seventeen saved designs have exactly that root matrix. The transform
therefore is observed in the output, rather than inferred only from moments.

## Per-case disposition

Letters follow the selected rows in the local run table. The private letter
lookup and all measurements remain in ignored `.lane/`; no source identifiers,
dimensions, coordinates, or design geometry are reproduced here.

| Case | Cause | Fix or handoff |
| --- | --- | --- |
| A | Automatic stand-up | Use `--keep-axes`; no reader handoff |
| B | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| C | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| D | Automatic stand-up | Use `--keep-axes`; no reader handoff |
| E | Automatic stand-up | Use `--keep-axes`; no reader handoff |
| F | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| G | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| H | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| I | Automatic stand-up; bounds discrepancy remains | Keep axes for pose; exact-shape disposition unresolved |
| J | Automatic stand-up; small bounds discrepancy | Keep axes for pose; exact-shape disposition unresolved |
| K | Automatic stand-up | Use `--keep-axes`; no reader handoff |
| L | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| M | Automatic stand-up; repeated bodies | Use `--keep-axes`; match bodies by placement |
| N | Automatic stand-up; small centroid discrepancy | Keep axes for pose; exact-shape disposition unresolved |
| O | Automatic stand-up | Use `--keep-axes`; no reader handoff |
| P | Automatic stand-up | Use `--keep-axes`; no reader handoff |
| Q | Automatic stand-up | Use `--keep-axes`; no reader handoff |

## Evidence and limits

Compared the existing SolidCraft evaluation JSON for every body against the
supplier STEP evaluation. All body counts agree. Matching repeated bodies by
centroid after applying the known rotation resolves the misleading mismatches
from volume-only sorting. Every centroid agrees within the comparison tolerance;
most bounds agree to floating-point precision, with the exceptions above.
This is evidence for placement, not a proof of identical surfaces.

No conversion geometry or default orientation was changed: that would break the
existing default-output rule. The fix for source-frame comparisons is the
existing explicit `--keep-axes` option. The format guide now explains that option,
the transform, and the limits of scalar comparisons. A synthetic regression
uses an asymmetric off-origin point to check the saved import and history
occurrence transforms in both orientation modes; its values are invented.

Exact surface equivalence, and a justified refusal or flattening rule for a
confirmed shape error, remain unresolved. Do not treat these cases as newly
certified exact conversions. In particular, the remaining measurement
discrepancies do not identify a native record or justify disabling otherwise
working conversions without further geometry evidence.

## Principal directions

Ran the released SolidCraft CLI's `assembly.mass_properties` on both inputs
for every case (34 successful calls). Combined occurrence inertia tensors about
the total centroid with the parallel-axis theorem. All seventeen satisfy
`I_output = R I_STEP R^T` within the comparison tolerance for the same rotation
`R` above. Computed symmetric eigendecompositions as well. For repeated or nearly
repeated principal moments, individual principal vectors are not uniquely
comparable; tensor covariance is the reliable comparison of those eigenspaces.
These checks establish a common pose explanation without estimating a transform
from a symmetric body's ambiguous axes. They still do not certify exact surfaces.

## Checks

- Passed: formatting, changelog fragment validation, whitespace diff check,
  and portable test socket-accept check.
- Targeted synthetic Rust regression submitted via buildq; refused by buildq's
  public-code policy, which requires draft GitHub CI. It has not run.
- Version gates and supported SolidCraft window: unavailable because the scripts'
  remote host could not be resolved. No version gates were changed.
- All private diagnostics and logs are ignored under `.lane/`. No native file
  bytes were decoded by Dutchman or by these diagnostic scripts.
- Still required: draft CI for the Rust test and routine Rust checks; exact
  surface comparison for the three measurement exceptions before asserting
  shape equivalence or proposing a supported refusal/flattening rule.
