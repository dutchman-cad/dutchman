### Command line and install

- `dutchman module write FILE --with MODULE` hands a design and its feature history to a module that writes another program's files, and shows what the module kept, froze, or dropped. `--json` prints the same as `dutchman.module-write/1`.
- Modules are run with a stop for too much output while they work, a reply that is never cut short, and no secret-looking environment variables. See [Modules that write](docs/modules.md#modules-that-write).
