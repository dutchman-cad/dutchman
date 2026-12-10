# Assertion lane h1: cadmpeg-main fixture compatibility

Baseline: Dutchman 631d4587, cadmpeg 20300339a8; failure evidence is the Ubuntu
3eb0ee46 log named in the brief. No tests ran here. This is a partial repair;
114 supplied failures remain unresolved, and the three changed tests need CI.
No expected values, goldens, production behavior, or legacy adapters changed.

## Grouping and accounting

Before editing, `.lane/group_failures.py` and the initial grouping command grouped
all 117 supplied rows by file, panic line, and message. There are 110 exact
symptom groups: six attached-plate failures at history.rs:11083, two transition
assertions at :1830, two missing-vertex_bends failures at :10327, and 107 singles.
The initial inventory is `.lane/groups.tsv`; per-test log excerpts are in
`.lane/failures.txt`. `NOTES.causes.tsv` tracks all 117 names and dispositions.
The grouping script reads only the supplied rows and their matching panic blocks;
it does not execute tests. Classification is triage, not proof of a shared fix.

| Evidence group | Tests | Disposition |
| --- | ---: | --- |
| Typed axes and native kind | 3 | Fixture inputs repaired; CI pending |
| Missing projected feature_input_topologies | 6 | Adapter/evaluation repair needed |
| Native fallback visible in log | 21 | Adapter dependency; retain assertions |
| Missing projected/output fixture row | 14 | Replay after adapter repair; underlying causes unproven |
| Lost output body names | 3 | Adapter/output projection repair needed |
| Double-tagged loft point | 1 | Adapter operand repair needed |
| Unsupported native curve variant | 1 | Adapter operand repair needed |
| Contour-flange typed operands | 3 | Adapter operand repair needed |
| Historical face evidence lost | 4 | Adapter/selector repair needed |
| FreeCAD helix tool evaluation | 1 | Decoder/evaluation diagnosis needed |
| Other behavioral/report mismatches | 60 | Further diagnosis and replay needed |

## Changes and unchanged meaning

- `revolve_axis_sources_use_the_resolved_line_placement`: use (0,0,-1)
  instead of (0,0,-2). A typed design direction must be unit length. Both
  describe the same oriented line through (0,0,3), and the expected output
  direction was already (0,0,-1). This removes the deserialization failure;
  subsequent mapping assertions still need CI.
- `partial_circular_patterns_include_both_ends`: use (0,0,1) instead of
  (0,0,2). The axis line, 90-degree span, three instances, and expected bounds
  are identical. This removes the same typed unit-direction failure.
- `a_design_cadmpeg_decodes_no_feature_of_is_a_stop_not_a_design_without_history`:
  use `inventor:class-0843c7c2` for the synthetic native kind. Native kinds now
  require a codec-qualified name. The opaque class token still names the same
  unsupported synthetic operation; both stop/report assertions are retained.

## Required adapter work (reserved to other lanes)

Do not change expectations to accept any of these losses.

- `common/legacy*.rs` cannot be edited by this lane. The six attached-plate
  tests edit model.feature_input_topologies, which Rows::finish does not emit.
  Their edge endpoints, interior, tangent, producer and consumer must survive
  edits through stored design evaluations. Adding an empty model array only
  hides the panic and loses the tested concave/translated edge geometry.
- Rows::row initializes outputs to empty. The sweep/loft tests have null body
  names versus ["unit cube"]. Preserve fixture output identities through design
  evaluations and project proven producers; do not infer ownership from the
  last feature or rename a final body unconditionally. The full cube golden
  also loses body appearance, parameters, a parameter-bound constraint and a
  coincident constraint; updating the golden would accept real losses.
- Loft point adapter wraps a tagged point inside `resolved`, whose value must
  be XYZ. Preserve vertex provenance separately and resolve its position.
- Contour flange needs vertex_bends and a lossless representation of centered
  thickness; do not replace an unsupported centered option with a supported
  side, since this test expects a specific refusal.
- Unsupported sketch geometry cannot be deserialized as Curve::native. Keep
  its unresolved/reference evidence without inventing a drawable curve.
- Hole-to-face fixtures must preserve historical cap identity and sampled
  geometry in the typed selection/evaluation. Four tests stop before asserting
  conversion because the cap cannot be proven. Never bypass that proof.
- Native-fallback rows include profile selections, transition_geometry evidence,
  reference sketches, and primitive/stored operations. The two transition tests
  share a panic site, but unchanged vs changed/absent evidence has deliberately
  different semantics. Preserve the source evidence rather than accepting a
  different mapped count.

## Remaining investigation

The 60 residual mismatches are explicitly unresolved, not all proven adapter
bugs. Evidence includes: hole emitted as extrude or missing hole fields;
profile selection changing all/curves/points; missing parameters in assemblies;
helix Pitch becoming literal 5 mm; sketch-axis revolve becoming a resolved line;
pattern/mirror histories stopping early; primitive output becoming sketch/import;
stored-history reference sketches disappearing; spline loss/report differences.
The log's left/right values were inspected for these distinctions. The 14 None
panics likewise need replay to locate which projected/output row is absent.
FreeCAD's helix fails model checks because an evaluation claims a tool body
inconsistent with its operation; it needs independent investigation.
The inventory retains every affected test so none is silently removed from scope.

## Checks and outstanding validation

- `cargo fmt --all --check`: passed.
- `git diff --check`: passed.
- `python3 scripts/changelog.py check`: passed after using the allowed cadmpeg heading.
- Inventory script: 117 rows accounted for; 3 fixture repairs, 114 unresolved.
- No cargo build/test or generator ran; no buildq job exists. The brief forbids
  tests here. CI must run the three changed tests and replay all 117 tests after
  adapter repairs. Completion of behavioral acceptance is blocked on those
  repairs and on diagnosis of the residual mismatches above.
