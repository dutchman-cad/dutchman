### Command line and install

- `dutchman module check NAME_OR_PATH` checks a module that writes against its contract, for people who write one. It runs the program on a small design built into Dutchman, or on your own with `--file`, and says point by point what passes, what fails (with what to change), and what it could not check. It exits 0 only when nothing failed. `--json` prints `dutchman.module-check/1`. See [Check a module you wrote](docs/modules.md#check-a-module-you-wrote).
- The example module `dutchman-summary` now treats a step of a kind it does not know like an unread step, as the history format asks.
