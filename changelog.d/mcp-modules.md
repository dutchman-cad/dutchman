### Command line and install

- An assistant can use modules through the MCP server. `list_modules` shows the installed modules and what each reads and writes without starting any, `design_history` returns a design's feature history as `dutchman.history/1` (whole, by a range of steps, or as a summary with the count per step kind and the reason of each `unread` step), and `module_write` writes a design with an installed module and says what became of each step. It keeps an existing file unless `overwrite` is true. Installing and removing a module are left to a person.
