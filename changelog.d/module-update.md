### Command line and install

- `dutchman module update [NAME...]` updates the community modules you installed to the newest version on the list. It shows one table of what changes (name, versions, author, repository), asks once, and updates one by one with the same checks as `install`. One that fails keeps its old version and does not stop the others, and the exit status and `--json` (`dutchman.module-update/1`) say which failed and why. A withdrawn module is never updated, only named with its reason. A module that moved to another repository or author needs its own yes, which `--yes` does not give.
- The desktop app shows the same warning in its question before **Update** when the repository or author of a module changed since you installed it.
