# Parameter names in every format

State: code, tests, docs, and changelog are written. Nothing has been compiled or tested.

## Done
- Every format uses the checked path; the Creo-only switch is gone.
- Extrude distances (both sides), thin start offsets, and flange height, angle, and radius moved onto it.
- A name from another feature's dimension is refused.
- Limit: 24 rebuilds with names plus one with numbers, per design or part. Two when all names agree.
  The check ends after two rebuilds without an answer.
- Assembly parts are checked one by one; names follow the assembly's renamed parameters.
- Tests: f3d, sldprt, and creo; a differing rebuild; verification off; a silent evaluator; the limit;
  another feature's dimension; each side of a two-sided extrude; assembly renaming.

## Behavior to know before merging
- Without SolidCraft or with verification off, extrude distances, partial revolve angles, and flange
  sizes that used to be names are now numbers.
- Suppressed features and those past the rollback marker keep numbers and are not counted in the note.
- Dutchman used to put the first side's name on the wrong side of a two-sided extrude that runs
  against its sketch. Fixed here.

## Expectations changed (no golden file changed)
- an_extrude_distance_follows_the_parameter_that_sets_it
- an_inventor_extrude_distance_keeps_its_expression_and_follows_the_user_parameter
- an_inventor_part_keeps_its_parameter_expressions
- a_partial_revolve_angle_follows_the_parameter_that_sets_it
- only_an_outer_face_flange_height_follows_its_parameter
- blend.rs: a_fillet_of_any_format_offers_its_parameters_name (was Creo only)
- The thin.rs tests and the shell test in history/mod.rs follow the changed code.

## Not tested
- buildq refused the test run (public code goes to CI). Not worked around. Commands: .lane/next-job.sh.
- Most likely to need a fix: tests using the stand-in evaluator, first of all the Inventor fixture
  expecting `d5`; and tests with verification off that see the "kept as numbers" note.

## Checks
- Clean: rustfmt 1.97.0 on all changed files, doc anchors, doc links, message wording, version gates,
  test accept, safe output.
- Failing on lines this change did not write:
  - changelog.py check: `### Added` in changelog.d/unstated-flange-edge.md. It stops there, so it may
    not have reached this change's fragment.
  - Oxford comma: docs/history.md:614, 615, 619 and docs/json.md:3084.
  - American English: "labelled" in crates/dutchman-solidcraft/src/evaluator.rs:420.
- check-rust-policy and check-source-policy do not exist in this repository.
