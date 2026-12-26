### Formats

- OpenSCAD scripts no longer count a flat shape between solids as a difference when both programs leave it out.
- Circles and cylinders follow explicit `$fa` and `$fs` settings that give fewer than 9 sides, and a rotation about a zero axis leaves its shapes in place.
- Recursion errors explain the limit in plain words, and errors after rewritten ranges and loops keep the script's line numbers.
