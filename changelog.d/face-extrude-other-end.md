### History

- Extrudes of an end face of an imported Fusion body now convert when the source records the
  face at the opposite end of an identical profile, as on a bar of aluminum extrusion.
  The next feature's face or the final shape decides which end is used.
- Several face extrudes in a row on one imported body are now kept when the last one's result
  matches the source, instead of stopping at the first.
- Extruding a face with a hole keeps the hole open, and a face whose edges SolidCraft splits
  into pieces is found.
