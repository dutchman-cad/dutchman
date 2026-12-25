### Assemblies

- A component that is only placed mirrored no longer leaves its unmirrored original in the design,
  where SolidCraft showed it as an extra body.
- When a component can't be mirrored, its mirrored placements are still left out and named, and the
  result now counts as partial (exit code 3) instead of complete. If it is placed nowhere else, the
  component itself stays in the design.
