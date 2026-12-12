# Large-design memory audit (#227, #1661)

Scope: one `dutchman convert` of F3D/F3Z to SolidCraft. Sizes below are
structural estimates, not measured RSS: M is the decoded complete IR, G its
geometry, H its history/design/native records, S the STEP text, J the expanded
JSON tree, and Z the output archive. J can be several times M. No private files
were used. Output semantics and default settings are unchanged.

## Decode to write

The CLI calls core conversion, which reads via `read_with_progress` and
`assembly::read`, decodes via `decode_file` / `source::decode_source_bytes`,
prepares local components, then invokes the SolidCraft writer and safe output.
`decode.rs` consumes `decoded.into_parts()`; this transfers the IR, rather than
cloning it. Input bytes coexist with the decoder's allocations until decode
returns; decoder session storage and its retained-byte budget belong to cadmpeg.
These changes cannot lift that budget or promise a particular maximum file size.

| Site | Extra live storage | Status and reason |
| --- | --- | --- |
| Core `decode_file` and codec decode | input bytes plus decoded M and decoder workspace | Not fixed: codec API borrows the bytes; native decoding belongs to cadmpeg. |
| `decode_archive_parallel` / archive composition | member models plus composed M | Not fixed: codec composition owns this boundary; serial/parallel policy unchanged. |
| `assembly::local_components` and `slicing::Packed` | compact JSON text plus structure/history JSON alongside M | Not fixed: already avoids expanding geometry rows; index borrows raw geometry. Projected placement edits still need owned structure. |
| `assembly::typed_part` | sum of selected part geometry/history alongside root M | Not fixed: already selects typed rows, never the entire model per part; parts must survive into writing. Shared references would change public Model ownership. |
| `assembly::historical_component` | formerly M plus resolved assembly tree, then J and selected part | Fixed in part: construct only source metadata, history/design/native and the historical topology; never clone current G or resolved assembly only to discard them. H and its JSON remain necessary for existing slice traversal. |
| `hidden::filtered` | one IR clone alongside M, after its JSON planning temporary is released | Not fixed: filtering can fail and must preserve the original, and borrowed callers also use it. Already drops the planning JSON before cloning. |
| `ir_wire::to_value` | J alongside M; omitted-history values are moved into J | Not fixed globally: consumers edit and traverse wire-shaped rows. Replacing all readers with typed access is a broader port. Definition sketch IDs now borrow the source slice instead of cloning it before serialization. |
| `ir_wire::to_string` | bare wire text plus final text and omitted-history values | Not fixed: existing raw-value splice preserves omitted arenas; streaming the CADIR serialization needs a separate wire serializer. |
| SolidCraft `history::map` and `imported_restated` | full J alongside M and S | Not fixed: Context borrows model, geometry and design rows throughout mapping, including fallback paths; a partial serializer needs a complete reader contract audit. |
| `ReadView::new` | full J alongside borrowed M | Not fixed: scoped-reader boundary owns a snapshot; graph callers are staged stored-body/dress-up/sweep/sheet readers. This is not an unconditional extra snapshot in ordinary Fusion conversion. |
| `ReadView::snapshot` / staged blend reader | another J, subsequently replacing model/design/geometry | Not fixed: staged reader, not ordinary conversion; snapshot contract remains unchanged. |
| `placements::prepare` | selected component tree again alongside input assembly | Not fixed: placements/reflections and joints modify the prepared tree independently. It already avoids recursively cloning a subtree before preparing it. |
| SolidCraft `flattened_assembly` | M plus assembly tree transiently cloned before assembly removal | Not fixed: rare geometry-bearing root with no importable placed part; replacing Model ownership needs a separate writer view. |
| SolidCraft historical-profile confirmation | candidate Model clone alongside source | Not fixed: mutable trial conversion must retain source for fallback. |
| SolidCraft `verdicts::container_verdicts` | aggregate IR clone with filtered history | Not fixed: retained verdict model has its own lifetime and maps against original geometry. |
| `step::helix_loss` | formerly full J alongside M | Fixed: serialize only procedural surfaces, the sole arena inspected. |
| STEP input retained in core `decode.rs` | S alongside input bytes and M | Not on Fusion input; unchanged because downstream pass-through must retain original text. |
| SolidCraft writer STEP pass-through | formerly another S alongside retained source S | Fixed: borrow with Cow; generated Fusion STEP remains owned. |
| SolidCraft writer after packaging | S alongside Z through opening/mesh/thumbnail work | Fixed: explicitly release STEP after the last packaging use, before final import checks and postprocessing. |
| `Container::new` and history/import design packaging | S plus compressed Z and document tree | Not fixed: STEP is borrowed into blob compression, not cloned as bytes. Z remains buffered for replay checks and atomic output. |
| `Container::finish` | serialized document bytes plus document tree and growing Z | Fixed: stream JSON directly to the same ZIP entry with the same compression settings and serialization. |
| CLI reproduction capture and core `repro_members` | Model/IR clone alongside original | Not ordinary convert: explicit local reproduction needs an independently mutable retained model. |
| SolidWorks configuration/cache and package per-instance copies | up to M or component subtree | Not on F3D/F3Z conversion; configuration selection and instance overrides require independent state. |

## Validation

No helper contract changed, so no new unit tests were added per the brief.
Formatting and whitespace checks are run locally. Compilation, existing component
history tests, container tests and synthetic Fusion output comparisons remain for CI;
no cargo build/test is permitted in this lane. No memory benchmark was run.

The brief explicitly requests `### Fixes` for the changelog. That takes precedence
over the repository's allowed-heading list; the changelog checker will reject that
heading until the fragment is reclassified or the checker accepts it.
