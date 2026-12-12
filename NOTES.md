# Additive design-layer Fusion reader

The private `design_layer` namespace carries PR #1583's history projection,
read view, wire adapter, design joints reader and stored-edge sampler. Existing
modules and tests remain in place. `DUTCHMAN_DESIGN_LAYER=1` enables the experiment;
its value is cached once in dutchman-core. It has no visible setting or public docs.

Dispatch is in `decode::decode_unguarded`, at the existing history projection.
Only non-drawing .f3d/.f3z design reads dispatch. Main still reads and validates
geometry, applies its resource/planning checks and retains its report. The new
reader separately decodes Fusion with upstream cadmpeg, projects history, and
transfers those rows through JSON into the fork's typed model. A declined design
projection fails explicitly. There is no silent fallback to a partial projection.
The extra decode uses desktop resource limits and the input cap, but does not yet
share the planning deadline/feature budget or member progress callbacks.

Dependencies retain the fork pin and add renamed upstream core, IR and registry
at 40feac02d920e68cda28782df1def1fabe8eda4a. Lock package entries were copied
from the available reference and source-qualified for both stacks. IMPORTANT:
the local origin/cadmpeg-main-switch reference currently pins 5f5928f, and its
history contains no 40feac0 Cargo.toml pin. The copied lock metadata and reader
APIs therefore require validation against the requested commit in CI. Dependency
manifests were not available here to verify links-key conflicts. Do not treat this
as a compiled or validated dependency resolution.

Reference design-history tests are copied into the private namespace, excluding
`extent::face_operand_tests::current_faces_do_not_require_or_replace_input_topology`,
listed as failing in switch-805/dd85-nonhistory.txt. Main tests are untouched.
Reference read-view, wire and joints tests accompany their private adapters.

Next steps by format:
- Fusion: compile against the requested pin; exercise opt-in pin corpus, bounded
  planning and archives; validate projected historical geometry IDs against main's
  geometry IDs. Port upstream component-history slicing before claiming assembly
  parity. Projected joint adapter is internal, not dispatched for export.
- Inventor, SolidWorks, Solid Edge, Creo, NX, CATIA, Alibre: keep main decoding,
  assembly, drawing and history paths; add separate guarded readers after Fusion.
- Onshape, FreeCAD, Rhino and neutral formats: retain main behavior, including
  when the environment switch is set. No writer, DXF or FreeCAD output port yet.

Validation: cargo fmt only; compilation, clippy, unit tests and corpus comparisons
must run in CI. No existing test expectations were edited.
