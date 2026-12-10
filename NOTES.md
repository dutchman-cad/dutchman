# PR #1583 assertion-failure triage

Baseline: 3eb0ee46; cadmpeg 20300339a8. Changes are unstaged and uncommitted.
This is a partial repair, not completed behavioral acceptance or a green-CI claim.
No expectations, goldens, legacy feature encodings, or production defaults changed.

## Reproducible cause grouping

Grouped the supplied switch-asserts.tsv by exactly (file, line, first panic
message), before editing. There are **333 failing tests in 277 exact groups**.
[NOTES.causes.tsv](NOTES.causes.tsv) contains every group and count, sorted by
count. The grouping script's initial output is also in .lane/cause-groups.tsv.
An equal panic site is a symptom group, not proof of an equal underlying cause;
in particular serde_json's index.rs merges unrelated fixture edit sites.

| Largest exact symptom groups | Count | Disposition |
| --- | ---: | --- |
| index.rs:78, index 0 of JSON null | 40 | Not repaired; history/topology fixture round trips need investigation and adapter work below. |
| history.rs:11083, None unwrap | 6 | Missing feature_input_topologies in projected model view; not repaired. |
| history.rs:20414, empty array index 0 | 4 | Not diagnosed beyond symptom; keep expectations. |
| index.rs:72, empty array index 0 | 4 | Not diagnosed beyond symptom; keep expectations. |
| history.rs:21465, None unwrap | 2 | Not repaired. |
| history.rs:10327, missing vertex_bends | 2 | Typed contour-flange fixture operands need adapter repair. |
| history.rs:18205, equality mismatch | 2 | Not diagnosed; keep expectations. |
| history.rs:1830, equality mismatch | 2 | Not diagnosed; keep expectations. |
| history.rs:20451, empty array index 0 | 2 | Not diagnosed; keep expectations. |
| index.rs:72, empty array index 1 | 2 | Not diagnosed; keep expectations. |
| Remaining distinct groups | 267 | One test per group; see inventory. |

File totals: history.rs 235, serde_json index.rs 47, assembly.rs 18,
FreeCAD tests.rs 9, topological_edges.rs 9, cli.rs 5, helpers.rs 5,
and one each in decode.rs, mcp.rs, ops.rs, preflight.rs, sketch.rs.

## Fixed

`decode::tests::alibre_history_rows_drop_the_history_note` supplied the old
model-history Feature object directly to the typed design Feature deserializer.
Its `definition.kind/value` fails before the behavior under test runs. State the
same sketch operation through `definition.operation`, with suppression represented
as a literal boolean; omit model-view metadata that is not a design Feature field.
The history-presence and loss-code assertions remain unchanged. This addresses
one supplied failure; runtime verification is pending CI.

## Confirmed remaining mechanisms and adapter requests

- `split_of_a_based_cube` edits `model.history_bodies[0]` after calling
  ir_wire::to_value. The design projector's Rows::finish does not emit a
  history_bodies arena. This explains a concrete member of the 40 JSON-null
  group, not necessarily all 40. The typed stored-state API exposes made_by and
  consumed_by instead. Fixtures must express the intended stored states through
  evaluations, retaining producer, consumer, state_of and geometry, rather than
  indexing an absent model arena. Do not add empty arrays to hide the failure.
- `polygon_attached_plate` edits feature_input_topologies at history.rs:11083.
  Plan computes input topologies for its own selectors, but Rows::finish does not
  expose them. A fixture that must edit sampled input geometry needs to edit its
  stored evaluation geometry. Merely adding the existing filtered plan inputs to
  the JSON view does not restore arbitrary history/result states.
- `face_origins_and_limits_preserve_historical_operands` is a production selector
  incompatibility, not an assertion update: body::named first deserializes an
  OrderedSelection, then requires target.kind=face/body. The pin's PickTarget
  instead uses Entity(TopoName). The current test's direct face target is rejected
  by that deserialization. Supporting structured names requires proving their
  identity against the historical input; deleting validation or guessing a final
  face would change behavior. The prior switch-proj notes describe face extent
  preservation but do not establish this identity resolution.
- Topological `ring` and `second` failures occur because label qualification also
  substitutes matching enum tag strings. Adapter qualification must distinguish
  identity/reference fields from enum discriminators. Do not replace every equal
  string recursively. This request belongs with the other lane's legacy adapter
  changes; legacy*.rs was not edited here.
- Contour flange vertex_bends, loft resolved-point `kind`, vector unit-length,
  short feature identities, and unsupported joint-family deserialization failures
  likewise need lossless typed fixture operands. The exact errors are retained
  in NOTES.causes.tsv. None justify changing expected refusals or geometry.
- FreeCAD Import-versus-PartialHistory failures already occur while constructing
  the shared synthetic history through common::legacy. Earlier notes identify
  profile and native fallbacks in this adapter. No macro goldens were changed;
  the remaining CLI/MCP/preflight/report assertions need replay after adapter
  repair to distinguish downstream symptoms from independent regressions.
- The earlier switch-rt notes already diagnose stored-body naming and assembly
  ownership/joint-offset defects. Their proposed fixes are not proof that these
  tests pass at this head. Placement, timeline, revolute-bound and ownership
  failures remain in the inventory and need targeted replay.

These requests require coordination with the lane owning legacy encodings. They
are not implemented in this patch. The 332 remaining supplied failures have not
been shown to pass; several are still undiagnosed. Completing that investigation
and the necessary production fixes remains outstanding.

## Validation

- `cargo fmt --all --check`: passed.
- `git diff --check`: passed.
- `buildq run dutchman /var/home/ray/builds/worktrees/switch-asserts -- cargo test -p dutchman-core alibre_history_rows_drop_the_history_note`:
  refused, exit 2, public-code CI policy (push a draft and use GitHub CI).
  No queued job or running test remains.
- No build or Rust test ran on fleet. CI must compile and run the targeted
  Alibre test, then replay all inventory tests following the adapter repairs.
