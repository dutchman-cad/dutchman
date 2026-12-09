### History

- Fusion fillets and chamfers whose tangent chain is off round only their listed edges, instead
  of running on along tangent edges the design leaves sharp.
- A Fusion curvature-continuous (G2) fillet stops the history there and says so in the report,
  instead of coming through as a circular fillet.
- Overlapping blend groups with different tangent propagation settings retain the original
  geometry with a named reason instead of silently losing tangent continuations.
