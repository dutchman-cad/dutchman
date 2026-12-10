# Fusion G2 fillets

Implemented the SolidCraft 0.54.1 target gate and curvature style for constant-radius Fusion G2 sets. Preserve per-set continuity through grouping and deduplication. Older targets retain a refusal naming 0.54.1. Curved input edges are refused; replay must prove straight selected edges and planar adjacent and end faces. Unproven geometry stops history. Existing replay verification remains required before keeping editable history.

Added synthetic tests for supported target versions, older-target refusal, planar geometry, non-planar side/end faces, curved edges, and missing replay faces. Updated docs/fusion.md and added a History changelog fragment.

Checks: cargo fmt --all passed; git diff --check passed; python3 scripts/changelog.py check passed.
Attempted buildq run dutchman ... -- cargo test -p dutchman-solidcraft curvature: refused with exit 2 by public-code CI policy. No job remains running.
Still required in draft CI: compile, targeted curvature tests, broader crate tests and normal CI checks. Released CLI round trips were not run locally.

Geometry proof is deliberately conservative: every neighboring edge at each selected endpoint must resolve to planar faces; missing topology is refused. SolidCraft replay also enforces its exact-fit constraints.
