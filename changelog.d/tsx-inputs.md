### Desktop app

- Keeping a tscircuit board up to date now watches every file the board is built from, not only
  the file you chose. Dutchman records the module's `source_inputs` (the entry, local imports,
  package, tsconfig and lock files, or the saved `circuit.json` in follow-build mode) in the link
  record, and Sync, `dutchman sync` and the app's changed list count the design as changed when
  any of them is edited or goes missing. The app says "Input file changed" or "Input file
  missing" and names the file. Other formats are checked as before.
