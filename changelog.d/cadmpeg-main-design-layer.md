### Formats

- Dutchman now reads designs through cadmpeg's design layer, on cadmpeg's main branch.
- A part converts in its saved configuration. When that configuration states its own parameter
  values, feature states, component states, or arrangements, the history isn't read yet: the
  final geometry stays and the report says so.
- Sketch text isn't supported yet: a sketch that contains text isn't rebuilt, and the original
  geometry stays. A fillet or chamfer set with its tangent chain turned off isn't marked that
  way yet, so SolidCraft can continue the blend along tangent edges; a history that no longer
  matches the source shape isn't kept as verified.
