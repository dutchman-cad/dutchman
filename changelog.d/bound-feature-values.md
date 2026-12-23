### History

- In every format, extrude distances, revolve angles short of a full turn, fillet radii, equal
  chamfer distances, shell thicknesses, and flange sizes that a parameter drives can stay
  formulas, so editing the parameter changes the feature.
- A new formula is written only when SolidCraft rebuilds the same bodies with it. Extrude
  distances, partial revolve angles, and flange sizes that already stayed formulas still do when
  that comparison is not possible. They become numbers only when the comparison differs, also
  when the check stops before it finds which name of a differing group is wrong.
