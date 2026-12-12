# Conversion read-state audit

This is a refactor of immutable reads; output policy, version gates and existing test expectations are unchanged. Counts below are estimates, not measurements. Let N be component count, F total features, S sketches, B bodies, and E distinct referenced stored evaluations. With a fixed number of features per component, F, S, B and E scale with N.

| Changed site | Enclosing conversion work | Before | After |
| --- | --- | --- | --- |
| `ir_read::ReadView::new` | Parameter, timeline, suppression and sketch-owner reads, including parameter reads reached from sheet features | Each call serialized the entire CadIr and projected all F features, including geometry/state reads | Reads only typed model/design arenas; no full-wire serialization or projection. The readers do not consume projected model-history rows. |
| `design_history::project` input-topology and final-output passes | Input-reading features, then all F projected feature rows | Rewalked the timeline for each input feature; resolved before/after states independently (up to about 3F resolutions) | One StateIndex/OutputIndex per projection; each referenced evaluation resolves once, at most E times. |
| `states::bodies`, `made_by`, `consumed_by`, `topology` | Feature output identification, historical-body imports and consumed-body recovery | Rebuilt timeline maps and resolved states for repeated feature/body queries, O(F+B) constructions | Mapping Context owns one shared index; retries cloned from that context share it through Rc. Successful and failed evaluation resolutions are cached. |
| `history::Context::output_body` and `extrude::output` | Output-body loops and feature mapping | Historical state reads per missing output, O(B) | Use the context's shared state index. |
| `history::base` produced/ambiguity checks, `nested_model`, `import_consumed` | Base features, historical imports and target recovery | Independent made/consumed/topology resolutions, O(F+B) | Use the same context index, including historical STEP inputs. |
| `history::stored_body_faces` | Replay evidence for stored feature results | Resolved each feature's state independently of body mapping, O(F) | Reuses context evaluation records. |
| `history::Context::source_length` | Sheet rule creation; BendReliefWidth and GapSize lookup per sheet feature | Two complete parameter reads/ReadView constructions per rule lookup, O(F) | One lazy parameter list per source context, shared by context clones. |
| `step::unwritten_surfaces` | STEP restatement, including historical bodies | Serialized/projected the whole document on the diagnostic path, potentially O(B) | Serializes only procedural surface records; never projects history. Each historical model has different geometry. |

## Other audited entry points

- `history::sketches_where` already shares `SketchWire` and mapped parameters between component sketch groups (7b40013e); `wire::only_arenas` remains behind that once-cell. It expands once for the source, rather than N times.
- `history::map_into` and `imported_restated` serialize once for their input model. Assembly parts, linked references and historical restatements can have different CadIr documents; their views cannot be shared as if they were the root document. `history::reference` creates a view for its separately decoded reference.
- Standalone `states` convenience functions retain their signatures and create a local index. Conversion loop callers now use StateIndex methods. OutputIndex's old lookup entry point remains only for existing tests.
- `decode::stored_state` resolves configuration snapshots, not feature/component/body/sketch loop reads; its desktop limits remain unchanged.
- FreeCAD and assembly slicing create views of selected or edited documents. These are different inputs; no cross-document cache is introduced.
- No global state, unsafe code or expectation updates were added. Cached topology is reference counted internally; APIs requiring an owned editable topology still receive a clone.

## Validation

Added a synthetic regression test comparing shared-index made/consumed/topology results with the existing entry points and checking that repeated evaluation record reads share the allocation. Existing expectations are untouched.

Only formatting and lightweight repository checks run in this lane. Compilation, targeted dutchman-core state/read-view tests, dutchman-solidcraft history/assembly tests, and a public-assembly timing/output comparison remain for CI. No performance speedup is claimed without that measurement.
