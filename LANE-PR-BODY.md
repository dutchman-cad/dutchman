## What changes

Some files don't say in a readable way which body a join, a cut, or an intersection changes, but
they store the model as it was before the step. When that stored model holds exactly one body, that
body is the target. We already used this, and then wrote the step for SolidCraft without a target.
SolidCraft reads that as "every body", so in a design with two blocks a cut meant for the first
block could also cut into the second.

Now the step keeps the body it was proven to change:

- **The rebuilt design holds one body at that step:** the step is written exactly as before.
- **It holds more:** the step lists the one body, and the others keep their shape. This follows the
  rules of a target list that a file names: SolidCraft 0.69 or newer, or 0.60 for a sweep.
- **It holds more, and nothing shows which one is meant:** the step is refused, and the report says
  so: "it changes one body, as the state stored before it shows, but the rebuilt design holds more
  than one body at this step and we can't tell which of them it is, so this is not supported yet".
  The step is never written to change every body instead.

This applies to extrusions, revolutions, sweeps, lofts, coils, helical sweeps that join, and solid
primitives. A join with no body before it still makes the first body.

A revolution of an open profile now keeps its target list too. Before, we checked the list and then
left it out, so the step changed every body, even when the file named one.

A body that gets no name in the rebuilt design, such as a contour flange or some imported solids,
now counts as a body, so a step beside it is no longer written as if only one body were there.

## For older targets

A design with several bodies that has such a step was written for older SolidCraft versions with a
step that changed every body. It now gets the reason that a named list gets there, which names the
version it needs, and the original shape is kept.

## Not in this change

- Which body a step changes when its stored state holds several bodies. That stays as it is.
- Released versions don't have this fault, so there is no changelog entry.
