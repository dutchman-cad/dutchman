### Command line and install

- `dutchman module info NAME` shows everything about one community module: what the list says,
  whether it runs on this computer, what is installed, and what to do next. `dutchman module list`
  takes words to search for, `--reads EXT`, and `--writes EXT`.
- An entry on the list of community modules can say whether the module takes an assembly, and name
  a page with help. Dutchman says why it left out an entry, when a name looks like another one, and
  where an installed program says something else than the list.
- For module authors: `packaging/module-list/` has a script that writes a list entry from the files
  of a release, an example release workflow, and a check that says what to change.
