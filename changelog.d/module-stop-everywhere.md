### Command line and install

- A stopped module now leaves none of its programs running on Windows, also one it started in its first moment, and on Linux, also one that moved to a session of its own. When Dutchman itself crashes or is killed, its modules are now stopped and their folders removed on Linux and macOS too. See [Limits](docs/modules.md#limits).
- A module's limits now also hold while a program it left behind keeps its output open, and folders it made unreadable are measured and removed too.
- More environment variables that look like secrets stay out of a module, such as `GH_PAT`, `OPENAI_KEY2`, `SSH_AUTH_SOCK`, and addresses or connection settings with a password in them. See [the list](docs/modules.md#environment-variables-a-module-does-not-get).
