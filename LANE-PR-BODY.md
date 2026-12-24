## What changes

SketchUp stores faces, not steps, so a converted part had a shape and nothing to edit. With the
**Full** preset and history kept, a simple part now also has the sketches and extrusions that make
it: a plate with round holes, a step of several levels, a tube.

- You can change the depth of each extrusion and the radius of each circle. Other sizes have no
  dimension yet.
- Lines drawn in the part stay in their own sketches, before the extrusions.
- The stored shape stays the result wherever the rebuilt one differs.
- A note says that the history was worked out from the shape and was not in the file. Another says
  how many parts keep their shape without one, and why.
- Fast, Standard, and Full without history give the same as before.

A part gets a history only when all its bodies are solid and made of outlines pushed along one
direction, and the outlines enclose the volume of the stored shape. In a part with several bodies,
only one of them can have several levels, as each further level is joined to all that is there. If
the finished design does not pass its checks with the history, it is written without one, with its
drawn lines.

SketchUp reading stays behind the optional `import-skp` feature, which is off in release builds.

## Not checked yet

Nothing here has been compiled, formatted, linted, or tested, and no file has been converted with
it. The new tests build their models in code and have not been run.
