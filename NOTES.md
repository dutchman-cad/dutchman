# Blend picks at cadmpeg 5f5928f3348de97b74fa18ac789db7a1385a3fad

The old mapper admitted only `target.kind = edge` and a pick with exactly one
field. Current Picked uses Entity(TopoName) or Native for B-rep operands, so
both structured names and picks with resolved/witness metadata were refused.
These findings are source inspection, not conversion results on private files.

Paths below are relative to the pinned cadmpeg checkout's crates directory.

| Input / codec | Blend edge operand | Geometry / identity carried | Evidence |
| --- | --- | --- | --- |
| sldprt | Entity(Bounded), falling back to Native with optional owner | Adjacent and end face names; native path. Pick constructor supplies no resolved id or witness. Group native text is provenance. | cadmpeg-codec-sldprt/src/design_v11/ops/picks.rs, edges, bounded_edge, text |
| f3d | Native for B-rep slots; other structured targets where available | Source witness from entering-state geometry; state-picks pass can attach resolved edge references | cadmpeg-codec-f3d/src/design_v11/read.rs (operand picks and witness), state_picks.rs, treatment.rs |
| par / psm | No decoded fillet/chamfer edge selection at this pin | No blend pick to resolve; timeline features do not project dress-up operands | cadmpeg-codec-solidedge/src/features.rs; no FilletSet/ChamferSet constructors in codec |
| ipt | Native, source selector index | Input edge witness: interior point, tangent, endpoints; source_pick itself has no resolved id | cadmpeg-codec-inventor/src/design_v11/operations/selections.rs, source_pick and edge_witness |
| prt (Creo) | Entity(Generated) when producer precedes consumer; Native otherwise; unread for unread operands | Native integer identity, no witness or resolved id in names.pick | cadmpeg-codec-creo/src/decode/build/design_v11/names.rs, pick; operations/selections.rs, edges |
| prt (NX) | Unread for EdgeBlend and Chamfer | No witness or resolved identity | cadmpeg-codec-nx/src/decode/design_v11/operation.rs, Definition::EdgeBlend and Definition::Chamfer |
| x_t | Geometry import, no native feature timeline decoder in this pin | No fillet/chamfer feature operand | No x_t codec crate at the pin; kernel geometry does not imply a design feature |

Resolution uses only the resolved evaluation state before the feature. State name
entries are retained alongside sampled edges and their adjacent face ids.
Generated/Blend/Instance names match stored edge names or one source-resolved
edge id that belongs to that input. Bounded names match stored names, or the
complete adjacent face-name set when no end constraints/discriminator are stated.
End constraints and discriminators without an exact stored name remain refused.
Native witnesses require endpoints plus the cached interior point (1e-8 absolute
coordinate tolerance, either endpoint orientation). Endpoints alone cannot prove
an arc. Unsupported witnesses, scoped/restricted picks, no match and multiple
matches remain refusals; native text is never interpreted as an edge id.

Synthetic tests cover legacy, bounded, generated, blend, instance and native
resolution, missing and ambiguous candidates, and restricted operands. The
SolidCraft helper now emits Entity(Generated) with a source-resolved edge id;
only its shape assertion was changed. Runtime tests are deferred to CI per lane
instructions; no cargo build or test was run locally.
