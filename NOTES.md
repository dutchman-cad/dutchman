# Map-stage audit on the #1583 base

Static audit only; no RailCore file was opened, no performance measurement was
made, and no CI profile was available in this lane. Complexity estimates below
are not claims about the measured 1779-second runtime.

## Changed

F = projected features, C = containers, N = name entries, B = final bodies,
S = scopes. Output identity binding in design_history::project previously called
states::final_outputs and states::named_outputs independently for every row.

- Timeline lookup rebuilt the container map and walked scope timelines per row:
  roughly O(F * (C log C + F)) for one scope. OutputIndex now builds that map
  once and walks each scope once, then performs O(log F) position lookups.
  Shared containers can still be walked once per scope, as before.
- Named output binding scanned N names per feature, then searched B final bodies
  for each matching name: O(F*N + N*B) overall in the fallback path.
  It now builds a final-body set and producer-to-bodies map once:
  O(B log B + N log B + N log F), then O(log F + returned bodies) per lookup.
- The index borrows producer ids and scopes. It retains the first occurrence of
  a timeline feature and preserves name-entry iteration order in output vectors.
  Row ordering, bound-body suppression, losses, evaluation selection and topology
  comparison are unchanged. No version gates or default conversion settings change.

Tests compare stored-state output bindings and named output bindings with the
scan-based implementation, including missing feature ids. A synthetic 2,000-feature
test checks every adjacent timeline position and empty output lookup. There is no
wall-clock assertion: shared CI load would make it unreliable. No CAD fixture added.

## Other audited costs and follow-up candidates

- states::consumed_by and made_by still rebuild timeline positions per call,
  linearly find evaluations and resolve stored states; final_outputs still scans
  evaluations and resolves before/after states per feature. Resolution may copy
  topology. A cache here needs a bounded lifetime and accounting for retained
  geometry; this change deliberately does not retain resolved assembly states.
- states::faces scans regions, shells and faces per candidate body, potentially
  O(B*T) for topology size T; final-body membership is still linear in the
  stored-state output comparison. Sources without stored evaluations do not
  enter these geometry comparisons.
- input_topology calls input_edges::sample per sampled edge. Each sample searches
  bodies, edges, curves, vertices and points: O(E*T) worst case. Sampling is capped
  at 2,000 edges; an indexed evaluator is a separate useful follow-up.
- Sketches already groups entities/regions by sketch. boundaries deduplicates with
  Vec::contains (quadratic in boundaries times boundary size), and selected
  rebuilds boundaries per whole region and scans them for loop indices.
  These are sketch-local, not whole-design entity scans.
- extent::faces uses Vec::contains for duplicate face detection, O(P^2), capped at
  10,000 selected faces. Its JSON parse is of the selection, not the whole IR.
- pattern body seeds scan input_topologies and selected bodies. The whole-wire
  serialization found in pattern.rs is test-only.
- timeline/scoped already builds container and feature indexes per scope read.
  Rows and Plan already index features, sketches and ownership. Scope dependency
  ordering still searches for the next ready scope and can be quadratic in S.
- ir_wire::to_value projects history while serializing the full document.
  parameter_history clones that document once if parameters exist.
  project also serializes design once and without_design_history serializes it
  again. These are per-call copies, not serialization inside its feature loop.
- The SolidCraft Context already lazily indexes rows and topology children,
  preserving first-match lookup. output_body resolves historical topology on
  demand. history/wire::only_arenas builds the full wire before selecting arenas;
  reference-body mapping builds another wire for the referenced model. Repeated
  component calls can amplify those costs. Reducing that wire requires preserving
  parameter, joint and Onshape postprocessing, beyond output identity indexing.

## Comparison with origin/main

Local git source comparison: main has no states.rs output-binding path and no
final_outputs/named_outputs calls in project; its rows initialize outputs empty.
Thus the repeated timeline/name work removed here is new relative to main.
Main's Sketches already groups entities by sketch, but lacks the current region
boundary/selection projection. The branch adds pattern and resolved-state extent
paths, so their costs cannot be attributed to an equivalent main implementation.

## Verification

cargo fmt --all passed. git diff --check passed.
Compilation, regression tests and performance profiling remain for CI: this brief
explicitly prohibits cargo except formatting. Suggested targeted CI command:
cargo test -p dutchman-core design_history
