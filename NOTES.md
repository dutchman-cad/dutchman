# FreeCAD mirror and full-turn history

## Confirmed failure

The supplied sw7 CI log, lines 33123–33125, fails the first assertion in
`cc0_freecad_mirror_and_full_turn_match_recipe_volumes`: `S13c.FCStd` has an
empty history report. Neither the pattern assertion nor volume replay is reached.

## Investigation and remaining work

Compared the projection/read boundary with `3f6081dc`. Before the switch the
model history was available directly; now `ir_wire::to_value` synthesizes it
through `design_history::project`. A failed `Plan::new` returns no model-history
rows. Its reason is recorded during decoding, but this test discarded that
report. The assertion now retains and prints decoding and writer losses, while
keeping every feature-count, pattern, and volume expectation unchanged.

The actual projection refusal has NOT been established. No missing cadmpeg
field has been demonstrated, so this is not a confirmed cadmpeg gap. Do not
infer or implement a timeline-order repair from the empty history line alone.
The next CI failure should name the decoding/projection refusal and distinguish
it from a downstream writer refusal. A production adapter fix remains blocked
on that evidence: cargo execution is prohibited on this machine, no built
Dutchman executable is present in this worktree, and the supplied log omitted
the decoding report.

## Checks and expected results

- `cargo fmt --all --check`: passed.
- CI still needs to run the unchanged semantic regression
  `cargo test -p dutchman-solidcraft --test history cc0_freecad_mirror_and_full_turn_match_recipe_volumes`.
- This diagnostic change alone is not expected to turn the test green.
- Required final behavior remains 7/7 rebuilt features and 11660.70799341 mm³
  for both S13c fixtures, and 5/5 features and 13006.19358586 mm³ for P08b.
- Protected files were not edited; no native bytes were decoded in Dutchman.
