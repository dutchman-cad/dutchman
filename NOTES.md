# Fixture migration follow-up

Baseline: PR #1583 at 7a939a89, cadmpeg 20300339a8. Changes remain unstaged.
No expectations changed. This is not a green-CI or full-acceptance claim.

1. Block / Ring — implemented typed sketch_regions translation alongside the
   existing sketch_profiles translation. Loop regions retain outer and hole
   boundaries. Trimmed regions use cadmpeg's Arrangement to convert directed
   parameter intervals into typed boundary fragments, rather than discarding
   ranges or treating the selection as the whole sketch. Existing extent and
   direction conversion is reused. Added a typed loop-region schema regression.
   Still to test: touching-square and directed half-disc regressions, and all
   trimmed region fixtures in history.
2. Hole — audited: partial_counterbore and partial_countersink already have
   typed encodings in legacy.rs, including absent dimensions. Unresolved entry
   remains blocked: hole.rs::entry in production has no typed head projection
   that yields the legacy unresolved-entry form. Native recesses instead return
   "a native recess is not projected yet"; an empty chamfer becomes partial
   countersink. Encoding either would change the required refusal. Production
   needs an explicit unresolved-entry projection before this fixture can retain
   that reason. Partial-form runtime failures still need CI diagnosis.
3. Modify — body seeds now use typed PatternSeeds::Bodies and preserve selected
   body IDs. Blocked beyond encoding: production pattern.rs::seeds unconditionally
   replaces every body selection with an unresolved body; it does not yet resolve
   the named body. Thus the body mirror success assertion still needs production
   work. No fixture fallback conceals that gap.
4. Copies — added typed progressive scale layout, retaining center, factor and
   count. Existing composite encoding retains both circular stages; existing
   linear encoding retains counts above 10000 for the projector's named refusal.
   Added a typed body-seed/scale schema regression. The broader negative matrix
   also contains native paths and nonuniform layouts not repaired here.
5. Sheet wall — final-body edge arrays now encode as typed flange picks, just as
   historical edge objects do. The projector must prove historical membership
   and retains its missing-input-edge refusal. Added a typed regression.
6. Input topology — partially repaired. Explicit edge membership now filters
   retained samples, so clearing edges no longer resurrects geometry from samples.
   Missing/null explicit surfaces now permit surface inference. Still blocked:
   independent tangent mutations cannot be represented by resampling a line
   carrier; wire-only shell edges are not sampled by production states.rs;
   historical cylinder inference and loop continuity/orientation remain incomplete.
   Completing these requires explicit per-fixture geometry and production wire
   sampling / a strategy for deliberately inconsistent sample assertions. Nearest
   final-body plane inference is still insufficient proof of historical surfaces.
7. Short selection-only identities — added recursive collection of edge, face,
   vertex and body labels in selection arrays even without an input state, using
   the same mapping for references. Display names and opaque native payloads stay
   unchanged. Added a no-input-state regression. Opaque native identities cannot
   safely be inferred; those remain opaque intentionally.

Validation: cargo fmt --all passed; git diff --check passed. No builds or Rust
 tests ran on fleet, as required. Draft CI must compile the new schema regressions
and run dutchman-solidcraft history and topological_edges, including negative
refusal tests. Supported-release round trips still require solidcraft-cli.

Acceptance: NOTES.md and COMMIT_MSG.txt supplied, changes uncommitted. Fixture
encoding repairs are ready for draft review; the production blockers and input
geometry gaps above mean the complete requested behavioral acceptance is not met.
