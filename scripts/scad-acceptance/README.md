# OpenSCAD acceptance

Run through buildq (Python 3 stdlib, isolated mode):

```sh
~/builds/convert-lead/cl-buildq run dutchman ~/builds/worktrees/scad-acceptance \
  --work --needs /home/ray/builds/solidcraft-releases/0.52.0 --output out \
  -- bash scripts/scad-acceptance/job.sh [input-folder]
```

Set `DUTCHMAN`, `SOLIDCRAFT_CLI`, and optionally `OPENSCAD`. `OPENSCAD` is a
shell-like command split with `shlex`, never executed through a shell. The default
is `openscad` on PATH, otherwise `flatpak run org.openscad.OpenSCAD`.
Flatpak inputs and outputs must resolve under HOME or `/var/mnt/inland/builds`;
use the worker work/output directory. `QT_QPA_PLATFORM=offscreen` is set by the job.
No OpenSCAD source or other GPL code is used.

The input folder contains one `expected.json`, schema 1, with units
`{"length":"mm","volume":"mm3","angle":"deg"}` and a `files` object keyed
by file id. Each entry has `recipe`, `twin`, `rev`, `scad` (relative filename),
`volume_mm3`, `volume_source`, `bbox_mm:{min:[x,y,z],max:[x,y,z]}`, `params`
(name-to-number), `fn` (integer or null), `curved` (boolean), and optional
`edit:{param,value,volume_mm3,bbox_mm}`. See samples/expected.json for a complete
example. Unknown schema versions fail clearly. Loading is isolated in
`load_expectations` for future fixture schema changes. Every discovered .scad
and every expectation must match; missing files/expectations fail.

`results.md` and `results.tsv` contain one row per file, sorted by id, plus totals;
any failed row exits nonzero. Conversion uses exactly
`dutchman convert input.scad output.sc --replace --json`; raw JSON reports are saved,
with verification and history included in the table. Measurements use
`solidcraft-cli eval` as in scripts/solidcraft-roundtrip.sh: sum body volumes and
union body bounding boxes. Timeline errors fail. Analytic volume tolerance is
1e-6 relative; each bbox coordinate uses 1e-6 * max(1, abs(expected)) mm.

Reference STL readers support ASCII and binary STL, including binary headers
starting with `solid`. Volume is the absolute signed tetrahedron sum, accumulated
with `math.fsum`; bbox spans all vertices. The reference column reports relative
volume delta against the analytic expectation and its tolerance. Straight geometry
uses 1e-6. Curved geometry with known fn=n uses max(1e-6, 4*(1-cos(pi/n))): four
times the relative radial chord error, allowing two swept angular directions.
Unknown fn (including adaptive fa/fs tessellation) uses 2%. This heuristic can be
insufficient for near-cancelling Boolean volumes; failures remain visible for
review. The same scaled tolerance applies to mesh bbox coordinates.

Parameter round trips confirm the expected names and evaluated values through
`solidcraft-cli exec --in design.sc parameters.list`, then run `solidcraft-cli eval design.sc --param NAME=VALUE`
and compare rebuilt volume and bbox against `edit` with analytic tolerances.
SolidCraft 0.52's help documents `--param` on eval as changing an existing
parameter before evaluation, without modifying the source design. The job saves
version, top-level/subcommand help and the parameter command registry. A missing
conversion remains `import not available` in columns a/c; a failed edit or rebuild
fails the row. Stale converted outputs are removed before each conversion.

The four samples are original CC0 geometry; analytic formulas are in each header.
Targeted harness tests run before the sample acceptance run. Their temporary STL
files are Python-only parser inputs, never sent to OpenSCAD.

For reference-only validation, pass `--reference-only` to run.py. Import columns
stay unavailable, and the full acceptance rows still fail, but the process exit
status reflects reference checks only. `reference-results.json` records each
reference's measured geometry, signed relative volume delta, tolerance and pass
status, plus counts and the ten largest absolute relative volume deltas.
Missing files or expectations count as reference failures too.

Run `fixtures-job.sh` through buildq with
`--needs /home/ray/builds/convert-lead/openscad-fixtures --output out` to check
samples first, then that schema 1 fixture set. Outputs are in
`out/samples-reference` and `out/fixtures-reference`.
