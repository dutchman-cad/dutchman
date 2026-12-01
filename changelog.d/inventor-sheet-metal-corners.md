### History

- Inventor sheet-metal parts now convert to an editable SolidCraft sheet-metal history: attached plates, flanges, bends, and unchanged corners map to their neutral history positions instead of stopping the history at the imported shape.
- Corners with tear or open relief treatments are proved by their bend attachment on single-edge and perimeter flanges alike, so parts with those corners keep the history past the corner instead of falling back to the imported geometry.
- Rectangular patterns that store their total extent instead of a spacing keep their derived spacing, and the faces a sheet-metal part adds back as its own thickness join the converted history as join extrudes.
