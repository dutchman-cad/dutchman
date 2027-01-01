# dutchman-parts-csv

An example [Dutchman](../../README.md) module in Python that takes an **assembly** and writes its
parts list. It is one file, `dutchman-parts-csv`, and needs nothing but Python 3 and its standard
library. Copy it to start a module of your own.

[`module-python`](../module-python/README.md) is the example for one part and its steps. Its README
also says how to make a program for each system, and how to install and list a module.

## Try it

You need an assembly Dutchman can read and Python 3.

```sh
dutchman module write robot.iam --with ./examples/module-python-parts/dutchman-parts-csv
```

That writes `robot.csv` beside the assembly. On Windows, `--with` needs a program, not a Python file
(see [One program for each system](../module-python/README.md#one-program-for-each-system)).

Without an assembly at hand, run it on the made-up one in this repository:

```sh
./examples/module-python-parts/dutchman-parts-csv info --json
./examples/module-python-parts/dutchman-parts-csv write docs/examples/module-history/assembly-two-parts --out parts.csv --json
```

`parts.csv` then holds:

| part | name | kind | material | instances | hidden | not_placed | state | reason |
|---|---|---|---|---|---|---|---|---|
| | cover.ipt | not_stated | unread | 1 | 0 | 1 | unread | cover.ipt: not found at its stored path or in the project folder |
| part-1 | block | part | not_stated | 2 | 0 | 0 | handed_over | |
| part-2 | bracket | part | unread | 1 | 1 | 0 | unread | handing an OpenSCAD script to a module is not supported yet. |

## The columns

| Column | Meaning |
|---|---|
| `part` | The part's id. For a part inside a sub-assembly, the ids from the top down, such as `part-2/part-1`. A part used in several places has the id of the first. |
| `name`, `kind` | As the design states them. For a file that was not found, its file name. |
| `material` | The materials the design states for the part's bodies. `not_stated` for a body without one, also beside another material. A note names each material the design states and Dutchman could not put on a body. `unread` when we could not read the part. |
| `instances` | How many there are in the whole assembly. |
| `hidden` | How many of those are hidden or suppressed, by themselves or because a sub-assembly they are in is. |
| `not_placed` | How many of those have no placement we could read, by themselves or because a sub-assembly they are in has none. |
| `state`, `reason` | `handed_over`, or `unread` with the reason. |

## What it does

- `info --json` says `"assemblies": true`. Without that field, Dutchman refuses an assembly before it
  starts the module.
- `write` reads the folder that [What a module gets for an assembly](../../docs/module-assembly.md)
  describes. It goes into the folder of each sub-assembly and multiplies: two wheel sets of four bolts
  are eight bolts. A sub-assembly has no row of its own, unless we could not read it.
- Two parts with the same `identity` come from one source, so they share a row, on any level. Parts
  without an `identity` are never taken for the same, even with the same name.
- A hidden or suppressed instance is counted, because it is in the design. Subtract `hidden` when you
  want only what shows. SolidWorks doesn't load a component it suppresses, so there is no instance to
  count: the module passes on the note that names it.
- A part we could not read stays in the list with its reason, and so does a file that was not found.
- A text that a spreadsheet would run as a formula (it starts with `=`, `+`, `-`, or `@`) gets a `'` in
  front. Names come from the design, so anybody could have written them.
- It reports each step of the assembly file as `dropped`: a parts list holds no steps.
- For a design that is one part, the list has one row.

## Make it your own

1. Copy the file to `dutchman-<yourname>`, and change `NAME` to the same name and `EXTENSION` to the
   extension you write.
2. Replace `write_file()` with the code that writes your file. `rows` has one dictionary for each part.
3. To place the parts, read `placement` of each instance in `add_assembly()`, and multiply the
   placements down the tree. The exact shape is `shape.step` in the part's folder.
4. Do not guess. Where the design doesn't state something, say so, as this list does.

`dutchman module check` tells you whether your module keeps
[the contract](../../docs/modules.md#modules-that-write). It hands the module a part, not an assembly,
so try yours on an assembly too.

## Tests

`scripts/tests/test_module_python_parts.py` runs this module on the example folder and on a made-up
assembly with a sub-assembly and shared parts. Run it with
`python3 -m unittest test_module_python_parts` in `scripts/tests`.

This example is licensed under Apache-2.0, like the rest of Dutchman.
