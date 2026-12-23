### History

- In assemblies, and in Part Studios that cadmpeg cannot decode, read Onshape sketch lines,
  circles, arcs, and points at their solved sizes when the bundle stores them. Sizes driven by
  a variable or a configuration were read as last drawn, and a circle drawn with no radius
  stopped every later step.
- Keep the rest of a sketch when a construction circle has no radius: it is left out with a loss
  that names it.
- Keep Onshape fillets that state the default edge overflow in assemblies.
