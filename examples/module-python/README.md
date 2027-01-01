# dutchman-steps-csv

An example [Dutchman](../../README.md) module in Python. It is one file, `dutchman-steps-csv`, and
needs nothing but Python 3 and its standard library. It writes a plain CSV with one row for each
step of a design and the sizes the step has. Copy it to start a module of your own.

For an assembly, see [`module-python-parts`](../module-python-parts/README.md), which writes a parts list.

## Try it

You need a design Dutchman can read and Python 3.

```sh
dutchman module write part.FCStd --with ./examples/module-python/dutchman-steps-csv
```

That writes `part.csv` beside the design and says, for every step, whether the module mapped it
or dropped it. On Windows, `--with` needs a program, not a Python file (see
[One program for each system](#one-program-for-each-system)).

`dutchman module export part.FCStd --out handover` shows the folder the module reads. You can run
the module by hand on it:

```sh
./examples/module-python/dutchman-steps-csv info --json
./examples/module-python/dutchman-steps-csv write handover --out part.csv --json
```

## What it does

- `info --json` says who it is: the schema `dutchman.module-info/1`, its `name`, its `version`,
  the module `interface` (1), and the extension it writes in `writes`.
- `write FOLDER --out FILE --json` reads `manifest.json` and `history.json` in the folder, checks
  their schemas, and writes `FILE`. It then prints the reply `dutchman.module-written/1`.
- Every step gets a row: its number, id, name, kind, `suppressed`, `rolled_back`, the outcome, its
  sizes (with the parameter behind each one), and the reason when it has one. A field the design
  doesn't state is written as `not_stated`.
- A step of a kind it knows is `mapped`. A step that is `unread`, or of a kind it has never seen
  (a newer Dutchman may add some), is `dropped`, with Dutchman's reason or a plain one.
- It names the shape file in a note and says when the design has none. A CSV holds no geometry.
- A file it can't read, or a schema it doesn't know, gives `{"ok": false, "message": "..."}`, and
  Dutchman shows the message.

Lengths in the history are in millimeters and angles in radians. The history's
[rules](../../docs/module-history.md#rules-for-the-whole-document) apply to everything you read.

## Make it your own

1. Copy the file to `dutchman-<yourname>`. The name has 1 to 40 characters: lowercase letters,
   digits, and hyphens, starting with a letter.
2. Change `NAME` to the same name, and `EXTENSION` to the extension you write.
3. Replace the CSV code in `write()` with the code that writes your file. Keep the rest: it reads
   the folder, reports every step, and answers the way Dutchman expects.
4. Decide for each step whether your file holds it: `mapped` (a step in the file), `frozen` (its
   result is in the file as imported geometry), or `dropped` (it is not). Say why, in a sentence a
   person can read.

Do not guess. Where the history says `null`, `not_stated`, or `unread`, say so in your file or in
your reply.

## One program for each system

Dutchman runs a program, so a module needs one file for each system it supports.

- **macOS and Linux:** the Python file is the program. Keep the first line (`#!/usr/bin/env python3`)
  and make it executable with `chmod +x`. The computer needs Python 3.
- **Windows:** Dutchman starts `dutchman-<name>.exe`, which a Python file is not. Make one with a
  tool such as [PyInstaller](https://pyinstaller.org) (`pyinstaller --onefile dutchman-steps-csv`),
  and name the result `dutchman-<name>.exe`. Build on each system you support, because the result
  only runs on the system it was built on. This is the one step this example doesn't show.

## Install and list it

- **For yourself:** copy the program into your modules folder (see
  [Modules](../../docs/modules.md#how-dutchman-finds-and-runs-a-module)) and use
  `--with <yourname>`.
- **For everybody:** publish the programs as release files of a public repository, and add an entry
  to the [list of community modules](../../packaging/module-list/README.md#get-a-module-listed).
  Every file you attach is the program, or a `.zip` or `.tar.gz` with only that program in it.

## Rules for a module

The full contract is in [Modules that write](../../docs/modules.md#modules-that-write). The short
version:

- Write one file, named exactly as `--out` says, and nothing else outside the working folder.
- Print one JSON object on standard output, under 16 MiB.
- Finish within 10 minutes. Dutchman stops a module that goes past it.
- Do not expect secrets in your environment: variables with `TOKEN`, `SECRET`, `PASSWORD`, and
  similar words in the name are removed.
- A module is a full program with the person's rights. Dutchman's limits are not a sandbox.

## Tests

`scripts/tests/test_module_python.py` runs this module on a public example folder and on made-up
ones with an `unread` step, a kind that doesn't exist, and a newer schema. Run it with
`python3 -m unittest test_module_python` in `scripts/tests`.

This example is licensed under Apache-2.0, like the rest of Dutchman.
