### Formats

- tscircuit boards open through the electronics module: a `.circuit.json` (or the `circuit.json`
  that `tsci build` saves) and a `.tsx` board file convert like any other board. A plain `.json`
  is treated as a board only when the module says it is one. A `.tsx` file needs the saved build
  or the tscircuit CLI (`tsci`); without it, Dutchman shows the module's message saying to install
  it or export a `.circuit.json`. Reading a tscircuit project is allowed up to five minutes.
