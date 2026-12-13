### History

- Keep editable chamfers when the design layer states the ordinary chamfer corner style, including the native string `"f3d:chamfer"`.
- Name unsupported native corner values and corner styles in refusal messages; see docs/guide.md for the supported defaults.
- Expand explicit connected G1 edge rules over stored input topology, preserving exclusions and exact circle carriers; unsupported rules stay named blockers (docs/guide.md).
