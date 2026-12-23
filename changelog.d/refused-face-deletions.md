### History

- A Fusion Delete Face that SolidCraft refuses is tried again with every face the design shows it removed.
- When SolidCraft can't make that deletion either, the body stored right after it is kept as a frozen shape, not rebuilt, and later steps build on it. The report gives the reason and says which steps are cut off.
- The replay script written for a refused Delete Face now uses the command name SolidCraft knows, `face.delete`.
