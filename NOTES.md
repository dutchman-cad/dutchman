# Fixture migration notes

Baseline: Dutchman PR #1583, cadmpeg 20300339a8. Changes are uncommitted.
This patch does not establish that the 164 input-topology failures are cleared.

## Input topology

Cause: legacy_sweeps wrote removed design.input_topologies. Current projection
resolves an evaluation immediately before the feature, then samples its topology.

Fix: connect legacy_states.rs (started from the supplied earlier attempt) to the
fixture adapter. It emits evaluated state deltas at the preceding timeline member
or container start, replaces competing evaluations at that position, qualifies
synthetic record IDs, shares vertices at equal coordinates, and reconstructs line
and circle carriers. Closed circles follow the supplied tangent. Explicit face
surfaces take precedence; matching final-body surfaces and nearest fixture-body
planes supply missing surfaces. Explicit face owners select the corresponding
body shell. Multiple input bodies remain multiple bodies, preserving the
projector's deliberate multibody refusal. Unattached edges are shell wire members.

Remaining / blocked acceptance: the helper is not yet a complete replacement for
all old sampled rows. Missing cylindrical surfaces with historical labels,
missing adjacency, and loop orientation/continuity need runtime verification and
further synthesis. Nearest-plane selection alone is insufficient to establish
all historical face meanings. Do not treat these as validated complete bodies.

There is also a representation conflict with the required unchanged refusal
reasons. In history.rs::edge_flanges_refuse_unproven_picks_and_unexpressible_options,
mutations independently clear `edges`, change `input_of`, or change a tangent
without changing the line. design_history/states.rs::input_topology derives edge
membership and input_of from the evaluation position and resamples tangents from
carriers; these independently inconsistent rows cannot all survive a topology
round trip. The line-carrier reconstruction currently does not retain an
independent tangent mutation. Resolving this requires a test-level strategy or a
production test seam; expectations were not weakened or rewritten here.

Production projection limit: states.rs builds edge_faces solely by traversing
face loops and samples only that map. Explicit wire-shell members are therefore
not sampled. topological_edges.rs has positive wire-path fixtures with empty
face adjacency. Those need fixture adjacency synthesis or production support
for sampling wire edges before they can pass.

## Short identities

Cause: historical selection labels such as lower and face labels do not satisfy
format:home:kind#key.

Fix: qualify labels collected from input-state edge/face/vertex/body identity
lists before translating either selections or states. Rewrite their references
consistently while preserving names and opaque native payloads. Add a regression
for lower/wall selection agreement and unchanged display names.

Remaining: labels that occur only in a selection, without any input-state identity
list, have not been audited. Runtime fixture validation is still required.

## Round trips

Cause/fix: synthetic reference-sketch features retained old ownership after edits
to product_definitions.sketches. Update an existing carrier's product_definition
when rebuilding scopes. Stored output evaluations formerly always used the first
scope; select the feature's actual container scope and state body ownership in the
delta. This also gives mirrored component histories their proper scope.

Earlier lanes already repaired container sorting and integer-versus-float transform
serialization; the supplied previous-head roundtrip log predates those fixes.

Remaining: assembly sketch visibility/report counts and mirrored-history loss
reporting need CI verification. Wire-edge/sibling appearance-name failures have
not been established as fixture defects; production document appearance naming
and assembly extraction need diagnosis. Expectations remain unchanged.

Joint offsets: the adapter imports dutchman-core/src/test_products/joints.rs.
Its design_joint maps slider distance to offset.z in preference to translation
z, while the round-trip test supplies translation z=9 and distance=7 independently.
The supplied failure reports z=0. The shared mapper and production joint projection
need diagnosis together; no fixture expectation was changed to conceal it and no
production source was edited in this lane.

## Validation

Passed: cargo fmt --all; git diff --check.
Added (not executed): historical label consistency, typed input evaluation with
multiple bodies and preceding position, closed-circle tangent orientation.
No Rust build or tests ran: fleet forbids cargo except formatting, and this lane
must finish for draft CI without waiting for a machine. CI must run the targeted
common::legacy tests, history, topological_edges, and assembly; release round trips
also need solidcraft-cli on the supported release window.

Full acceptance remains incomplete for the reasons above. This is a partial
fixture migration, not evidence that PR #1583 is ready to merge.
