### Command line and install

- `dutchman convert FILE --with MODULE` reads a file through a community module you name, by the same placed-parts package the electronics module uses and with the same time and size limits, and converts the result like any other design. The report says which module and version read it (`community_module` in `--json`).
- A module never reads a file because of its extension: you name it, and a module cannot take over a type Dutchman reads itself unless you do. See [Reading with a community module](docs/modules.md#reading-with-a-community-module).
