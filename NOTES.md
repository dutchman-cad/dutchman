# Assertion lane h2 — PR #1583

Baseline: 631d4587; failures from Ubuntu 3eb0ee46, cadmpeg 20300339a8.
This patch is a partial repair, not acceptance of all 118 tests. No tests ran.
All changes remain unstaged. No expectations or production defaults changed.

## Grouping and evidence

Before editing, `.lane/group.py` grouped the supplied 118 rows by exact panic
site and message and extracted each test's first full panic block from the CI
log. `.lane/groups.tsv` retains the exact symptom counts; `.lane/failures.txt`
retains the bounded per-test evidence. Assertion left/right values were inspected,
not just the first panic line. There are 112 exact symptom groups: four tests at
history.rs:20414, two at 20451, two at 21465, two at 18205, and 108 singletons.
`NOTES.causes.tsv` inventories every assigned row with its baseline site and a
provisional mechanism group. These groups distinguish confirmed evidence from
areas needing diagnosis; sharing a symptom does not prove sharing a cause.

| Mechanism or investigation group | Tests | Disposition |
| --- | ---: | --- |
| Parameter-only fixture | 1 | Rewritten; CI verification pending |
| Native feature adapter, explicit native blocker in full panic | 33 | Adapter handoff, unchanged |
| Parameter fixture round trip, missing parameter rows | 6 | Adapter handoff, unchanged |
| Sketch constraints and parameter expressions | 15 | Adapter operand/metadata handoff; replay required |
| Extrude drafts and historical limits | 10 | Adapter/projection handoff; replay required |
| Historical body binding and naming | 13 | Stored-state handoff; replay required |
| Timeline, ownership and partial history | 13 | Unresolved; replay after adapter fixes |
| Design/spatial projection fixture round trip | 6 | Unresolved; replay after adapter fixes |
| Other feature/replay assertions | 21 | Not isolated; remaining investigation |

## Change

`parameters_alone` now constructs actual design parameters in an empty scope,
instead of feeding model parameters through the legacy adapter. It states the
same lengths, angle, names, expressions, and ordering. The `half` expression
explicitly references W1 by identity; it is not just an unbound text token.
The empty-document subcase removes design parameters directly. Output and report
expectations are unchanged. This addresses the parameter-only test's empty
`params` versus three expected entries. Its CLI companion also uses this fixture.
Neither has been executed here.

## Adapter requests and remaining work

The brief reserves legacy encodings for other lanes. No `common/legacy*.rs` file
was edited. The following are concrete handoffs, not implemented fixes:

- The 33 native-blocker cases in the inventory include blends, inferred regions,
  consumed tools, feature profiles, checkpoints, and lofts. Their full reports
  explicitly contain `native is not mapped yet`, despite the short assigned panic
  lines omitting it. Preserve their original assertions and repair their typed
  operation operands in the owning lanes before replaying these tests.
- Six parameter tests index an empty projected parameters list in
  `cube_with_height_parameter` or `cube_with_bound_distance_parameter`.
  Preserve feature ownership and scope/timeline membership when synthesizing
  design parameters. Preserve identity dependencies as reference tokens, rather
  than only plain text. `legacy::parameter` currently drops dependencies and
  source properties, and `source_params::design` emits empty properties. Inventor
  AlongDistance/AlongAngle and explicit extent bindings need lossless metadata
  through both stages; weakening expression assertions would hide this loss.
- Constraint failures report native design relations instead of resolved neutral
  relations (including same-coordinate, projected copy, Inventor alignments).
  `bounded_conics_and_weighted_beziers_preserve_their_shape` fails deserialization
  on `axis_angle` in a parabola whose typed fields are vertex/axis/focal/range.
  Virtual/inactive/disabled constraints must retain those states. These require
  typed operand adaptation, not revised constraint counts or geometry.
- Draft assertions compare absent taper against the expected signed angle or
  symmetric taper. Plane-end assertions lose historical end proofs. Keep draft,
  start, direction, and selected historical-face operands together; the present
  projection refuses a stated draft rather than projecting it. Existing release
  gates and named refusals must remain intact.
- Split and naming tests need producer/consumer stored states with geometry and
  body identity; do not reconstruct history by selecting arbitrary final bodies.
  Body mirror currently reports an unresolved body reference. Source visibility,
  generated result naming, and consumed-tool naming assertions remain unchanged.
- Partial-history ordering mismatches include sketches emitted before an extrude
  rather than after it. Scope ownership, timeline order, orphan sketches, and
  automatic cleanup names require separate replay. The model-history-only
  projection test assumes an arena no longer stored by CadIr; establish a valid
  typed equivalent before deciding whether its expectation should change.
- Spatial tests lose feature lookups or emit empty-sketch placeholders. Preserve
  spatial carriers, constraints, endpoints, and parameter bindings in the adapter.
- `inventor_native_record_classes_explain_the_stop_without_guessing_sheet_metal`
  fails before planning: `sketch_profiles` is no longer a typed pick target.
  Translate its intended profile to the current selection type in its owning
  adapter; do not guess an operation from the source name.

The 21 other assertions are explicitly unisolated, not declared fixed or blocked
solely by the adapter. All 117 unchanged failures still need diagnosis or replay;
this lane does not establish a green baseline.

## Checks

- `cargo fmt --all`: passed.
- `cargo fmt --all --check`: passed.
- `git diff --check`: passed.
- No build, test, buildq job, or GitHub operation was run, per the brief.
- CI must run the parameter-only test and then replay all 118 assigned tests after
  the adapter handoffs. No runtime success is claimed.
