### History

- When a file doesn't say whether a fillet or chamfer runs on along tangent edges, we now compare
  both ways with the body stored in the file, and keep only the listed edges if that alone
  matches. The report says so when neither way can be confirmed. This needs SolidCraft 0.69 or
  newer.
- Fillet and chamfer sets that share edges but differ in tangent propagation now stay editable
  when one blend takes the same edges (SolidCraft 0.69 or newer).
