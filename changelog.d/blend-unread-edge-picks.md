### History

- Rebuild rounds and chamfers of straight edges from Solid Edge files, which give each edge by
  its two ends.
- Rebuild a round or chamfer that follows another one when the file gives only the shape of
  their edges, instead of stopping with "no edges selected".
- Keep a round with edges that can't be read only when the rebuilt part matches the original.
  Otherwise the report says how many of its edges are missing.
- Use an arc's ends to choose its edge when several arcs lie on the same circle.
