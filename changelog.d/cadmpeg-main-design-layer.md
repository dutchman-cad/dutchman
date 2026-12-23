### Formats

- Dutchman now reads designs through cadmpeg's design layer, on cadmpeg's main branch.
- A part converts in its saved configuration. When that configuration states its own parameter
  values, feature states, component states, or arrangements, the history isn't read yet: the
  final geometry stays and the report says so.
- Sketch text isn't placed from the design history yet: a history whose steps use a sketch's text
  stops at that sketch, and the original geometry stays.
