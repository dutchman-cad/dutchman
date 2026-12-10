# SolidWorks placement investigation

Letters A–G follow the order of the seven cases in the task brief. No private identifiers,
coordinates, dimensions, feature names, or geometry are included here. Private diagnostic
artifacts remain in the ignored `.lane/` directory.

## Confirmed boundary

SolidCraft 0.60.1 evaluated the STEP blob embedded in each supplied `dm.sc` independently.
For every case its bounding box equals the corresponding `dm-eval.json` bounding box after
undoing Dutchman's documented axis turn (absolute tolerance 1e-5 mm). Every embedded
body's bounding box differs from the supplied STEP evaluation. Thus the final occurrence
axis turn is not responsible for these differences. This comparison does not establish
where the earlier frame difference originates.

Six evaluated timelines contain a BaseFeature followed by sketches; rebuilding a sketch
solid cannot cause their discrepancy. E has an extrusion and needs separate upstream versus
history isolation. All seven archives contain an embedded STEP base, including E.

## Per-case disposition

| Case | Observed discrepancy after axis normalization | Confirmed location / remaining question |
| --- | --- | --- |
| A | Rotation and translation | Present in embedded base; native body frame versus supplier export frame unresolved. |
| B | Rotation around the long axis | Present in embedded base; a precise rotation is not established by bounds alone. |
| C | Off-axis origin | Present in embedded base; resolve final body placement rather than shifting sketches. |
| D | Off-axis origin | Present in embedded base; decoded model has multiple configurations, so verify configuration selection too. |
| E | Different axis frame | Embedded base and evaluated output agree in bounds; isolate the rebuilt extrusion before attributing to native decoding. |
| F | Large center displacement | Present in embedded base; resolve body-local to part frame before applying any correction. |
| G | Large center displacement | Present in embedded base; resolve body-local to part frame before applying any correction. |

## cadmpeg handoff: fields and expected contract

The available decoded `cm.json` exposes `geometry.bodies` as `id` and `kind`;
`model.configurations[].bodies` contains body IDs, not per-body transforms.
`native.sldprt.configurations` exposes identity, ordering, parent and properties but no
explicit placement field. Sketch frames are independently represented in
`model.sketches[].placement.frame`. Empty `model.assets` in these cases provides no
alternative asset placement to apply.

Expected contract: the selected final body's points, surface frames and curve frames must
all be expressed in the selected configuration's part frame, exactly once. Alternatively,
a body-to-part transform must be exposed explicitly and consumed exactly once. Sketch
frames must use that same part frame. Decoded contract: the fields above do not provide an
explicit body-to-part transform; the embedded final base differs from the supplier frame.
That is evidence for investigating the native body/configuration placement boundary, not
proof of a particular dropped native record.

The native record number, offset and transform remain **unresolved**. Dutchman must not
read native bytes to guess them. The SolidWorks decoder owner must identify the final-body
record and its placement/configuration association and compare it with a same-configuration
export, including the export coordinate-system selection. A bounds-only alignment cannot
recover a unique rotation for symmetric parts and is not a safe fix.

## Implemented safeguard and validation

Dutchman now reports `sldprt/placement.unverified` for SolidWorks parts with decoded bodies.
It explains that replay against decoded geometry is not independent native placement proof
and asks for a same-configuration STEP comparison before assembly use. Geometry is unchanged.
A synthetic unit-cube regression checks the code, severity and scope; empty geometry and
other input formats are excluded.

SolidCraft embedded-base evaluations: seven completed successfully. Bounds comparison:
seven agree with axis-normalized output and seven differ from supplier STEP.
The exploratory decoded-vertex bounds probe is inconclusive: curved-face extrema are not
necessarily vertices and decoded bodies include intermediate states. Do not use it as proof
of a missing transform. Sketch frame numerical alignment and native record identification
remain to be done by the decoder owner; no exact placement fix is claimed.

Lightweight checks passed: `cargo fmt --all --check`, `git diff --check`, and
`python3 scripts/changelog.py check` (after correcting the fragment heading).
Rust compilation and the new regression have not run on fleet. Required targeted follow-up:
`buildq run dutchman /var/home/ray/builds/worktrees/sw-placement -- cargo test -p dutchman-core solidworks_placement_is_explicitly_unverified`.
