# Snapshot memory audit (#227)

Audited on the cadmpeg switch branch, after #1583. Sizes below are allocation
costs, not `size_of` (which counts only vector headers). Let M = the source
CadIr's owned data, G = its current geometry, R = M - G excluding display
meshes stripped from the template, H_i = configuration i's resolved geometry,
and P_i = a component's own model. Arc/Rc clones share their allocations.
N means component placements; U <= N means distinct file/configuration pairs
within an assembly resolver, and C means retained named configurations per file.
These are source-derived bounds, not measured RSS.

| Site | Copy size and frequency | Disposition |
| --- | --- | --- |
| `decode::retain_configuration_geometry`, base template | One full M clone per decoded file with at least one retained configuration, then meshes released | Unchanged; template is private and preserves every CadIr field |
| Same, active configuration | One G + R copy per file with a retained active configuration | Necessary owned snapshot, unchanged |
| Same, stored configuration | Before: G + R followed by H_i, discarding G; now: R followed by H_i; once per retained inactive configuration (up to C per file, up to sum C across U unique inputs) | Removed the discarded G copy using mem::take on the private template, full clone, then restoration |
| `assembly::historical_component` | Zero copies, even for N consumed components | On this branch it returns None; there is no historical-body snapshot to optimize |
| `assembly::slice` / `typed_part` | Selected geometry, design and model records, approximately P_i, once per built component definition/layout, at most N plus holder/loose slices | Already filters records, does not clone M per component; existing field selection left unchanged |
| `assembly::read_cached` | Full decoded model copies on cache hits and initial cache insertion; configuration map clones share Arc snapshots | Up to O(N) reads across nested resolvers; local file/configuration cache limits reads to U per resolver. Necessary independently mutable resolved trees retained unchanged |
| `assembly::solidworks::select_configuration` | One full selected configuration CadIr (R + H_i), per newly loaded requested file/configuration | Needed for independently owned configuration/history edits; unchanged |
| `assembly::solidworks::resolve`, loaded tuple clone | Constant-size Rc clone per successful placement (N); underlying P_i is shared | Already shares the loaded part |
| `assembly` tree builder, external part insertion | Full referenced Model including nested assembly, once per built external part/layout (at most N) | Unchanged; owns the output assembly part |
| `assembly::keep_solid_edge_empty` | Full source Model clone immediately replaced by empty IR and no assembly, once per missing Solid Edge link (<= N) | Existing avoidable copy noted; immutable source and owned Model API require a separate ownership change to avoid it without enumerating Model fields |
| `parts::select`, `stop_at_feature`, `with_neighbours` | Full selected Model or subtree clones for explicit selection/diagnosis | Not an automatic N-component snapshot loop; unchanged |
| `dutchman-solidcraft::flattened_assembly` | Full Model clone including assembly before clearing assembly, at most once per writer conversion | Fallback for an assembly with no usable parts, not N snapshots; unchanged |

The changed path always clones the complete CadIr, so newly added fields are
retained automatically. Only geometry is temporarily removed, from a private
local template, never the source. Restoration happens before storing the output
or processing the next configuration. The active configuration still clones the
restored geometry. Resolved geometry and body ownership edits are unchanged.
No fallible operations or early returns occur between take and restoration.

The helper's contract is unchanged, so no unit test was added per the brief.
Existing tests `the_saved_configuration_is_the_document_and_another_is_its_stored_state`
and `resolved_configurations_place_distinct_bodies_and_components` cover active
and stored configuration geometry and component selection. Cargo tests are left
for CI: this lane permits cargo fmt only. This reduces transient allocation; it
does not eliminate retained design/native copies or guarantee a memory ceiling.
