### Command line and install

- An assistant can read an assembly through the MCP server: its parts, joints, and materials with
  `assembly_structure`, and the history of one part with `assembly_part_history`.
- `dutchman module export --step-shapes` also writes the stored shape after each step. A module asks
  for it with `"step_shapes": true`.
- `dutchman module check` also tests modules that take assemblies.
