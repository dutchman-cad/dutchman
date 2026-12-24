### History

- An extrusion that ends at a surface body keeps its length when a later step moves that body. If
  the file doesn't show where the body stood, the report names the later step.
- An end at an offset from a surface body is refused, with the reason, when the file doesn't say
  to which side the offset runs. It used to end at the surface itself.
- A stored body state that is out of date, stored twice, or incomplete no longer decides which
  bodies a step made or removed, or how a base feature's body looked.
