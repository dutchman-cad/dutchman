# Audit sketch boundary closure

The regression tests named `closure_audit_` in
`crates/dutchman-solidcraft/src/history/crossing.rs` use synthetic solved sketch
geometry. They exercise Dutchman's ordered trimmed-boundary selection, not native
fragment extraction. No native bytes or external fixture files are used.

| Situation | Synthetic example | Expected behavior |
| --- | --- | --- |
| Tangent arcs | A capsule with radius 5 mm semicircles, centers 10 mm apart, and horizontal tangent lines | Directed intervals close and supply an interior point. Tangency alone does not prevent closure. |
| Duplicate lines | A triangle with an additional reversed copy of its bottom edge | An unused duplicate carrier leaves the explicit region unchanged. Inserting the duplicate into the traversal breaks continuity and is refused. |
| Tiny gaps | A 10 mm square with a gap of 0.00099 or 0.00101 mm at one corner | The former closes; the latter is refused. The measured gap contributes to the clearance bound. |
| T junctions | A 10 mm square with a diagonal branch starting at its bottom right corner | An explicitly selected square closes. A traversal that follows the branch and then jumps to the top edge is refused. No alternate route is inferred. |

The local closure limit is `RING_CLOSES`, currently 0.001 mm. It is not a
file-stated source program tolerance. Raising it globally would change existing
selection and clearance proofs and is not justified by a source tolerance record.
The existing legacy angular-chart tests separately cover competing half-disc
regions; the finer interior search must not settle their ambiguity.

The diagnostic “fragment boundary does not close uniquely within sketch tolerance”
is absent from this checkout. The closest local refusal is “its trimmed profile
boundary does not close unambiguously or has no unambiguous interior point” in
`history/profile.rs`. Fixing native fragment extraction requires locating its
implementation and a decoded source tolerance contract first. Deduplicating native
segments here would neither fix that upstream failure nor establish that two
carrier identities represent interchangeable region boundaries.

This audit adds regression coverage only. It changes no conversion behavior or
existing expected output and therefore needs no user changelog fragment.
