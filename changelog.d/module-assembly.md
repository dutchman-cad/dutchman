### Command line and install

- `dutchman module export` now hands over an assembly: a folder for each distinct part and an `assembly.json` that lists every instance with its name, placement, and visibility. A part cut out of the assembly's file has no history of its own there, because we don't know which steps are its own. A module takes assemblies when its `info` says `"assemblies": true`. `dutchman module check` checks that field. For other modules, Dutchman still asks you for a part file (docs/module-assembly.md).
