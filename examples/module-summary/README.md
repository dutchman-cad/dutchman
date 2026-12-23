# dutchman-summary

An example [Dutchman](../../README.md) module that writes a plain text summary of a design:
its name, parameters, steps, and bodies. Copy it to start a module of your own.

A module is a separate program named `dutchman-<name>`. This one needs nothing from Dutchman: it
reads the JSON folder Dutchman hands it, with `serde_json`.

## Try it

```sh
cargo build -p dutchman-summary
dutchman module write part.FCStd --with target/debug/dutchman-summary
```

That writes `part.txt` beside the design and prints how many steps the module mapped and
dropped. `dutchman module export part.FCStd --out handover` shows the folder the module reads.

To install it, copy the program into your modules folder as `dutchman-summary` (see
[Modules](../../docs/modules.md)), and use `--with summary`.

## What it does

- `dutchman-summary info --json` says who it is: the schema `dutchman.module-info/1`, its `name`
  (which must match the program's file name), its `version`, the module `interface` (1), and the
  extensions it writes in `writes`. A module that reads files lists them in `extensions`.
- `dutchman-summary write FOLDER --out FILE --json` reads `manifest.json` and `history.json` in
  the folder, writes `FILE`, and prints the reply `dutchman.module-written/1`: for every step, the
  outcome `mapped`, `frozen` (kept as imported geometry), or `dropped`, with a reason. This module
  maps the steps it can describe and drops the ones Dutchman could not read, with Dutchman's reason.
- A reply of `{"ok": false, "message": "..."}` shows the message to the person.

It checks the schema of every file it reads, and says to update when it finds another one. Do the
same: a newer Dutchman may write `dutchman.history/2`.

## Rules for a module

The full contract is in [Modules that write](../../docs/modules.md#modules-that-write). The short
version:

- Write one file, named exactly as `--out` says, and nothing else outside the working folder.
  Dutchman checks the file and moves it into place, so a failed run leaves nothing behind.
- Print one JSON object on standard output. Keep it under 16 MiB.
- Finish within 10 minutes, and write at most 4 GiB. Dutchman stops a module that goes past them.
- Do not expect secrets in your environment: variables with `TOKEN`, `SECRET`, `PASSWORD`,
  `CREDENTIAL`, `API_KEY`, or `ACCESS_KEY` in the name are removed.
- A module is a full program with the person's rights. Dutchman's limits are not a sandbox.

## Tests

`tests/write.rs` runs this module, and programs that misbehave on purpose, through Dutchman's
module runner. `dutchman-misbehave` (in `tests/support`) is test-only: it hangs, floods its
output, writes too much, writes a link or a second file, and so on, depending on its own file
name. Do not copy it.

This example is licensed under Apache-2.0, like the rest of Dutchman.
