# dutchman-html-report

An example [Dutchman](../../README.md) module in Python that explains a design to a person. It is
one file, `dutchman-html-report`, and needs nothing but Python 3 and its standard library. It writes
one HTML page, for a part or for an assembly. The page has no scripts and no outside links, so you
can mail it, archive it, or print it.

## Try it

You need a design Dutchman can read and Python 3.

```sh
dutchman module write part.FCStd --with ./examples/module-python-report/dutchman-html-report
```

That writes `part.html` beside the design. You can also run the module by hand on a folder, such as
the public example assembly here:

```sh
./examples/module-python-report/dutchman-html-report write \
    docs/examples/module-history/assembly-two-parts --out frame.html --json
```

On Windows, `--with` needs a program and not a Python file. See
[One program for each system](../module-python/README.md#one-program-for-each-system).

## What is on the page

- **Every step, in order:** what it does in plain words, whether it is suppressed or rolled back, and
  the steps it refers to.
- **Its sizes:** each with its value and the parameter behind it. Angles are in degrees.
- **What the history leaves open:** the name of each field that is `null`, `not_stated`, or
  `not_described`, and the settings the source only names.
- **Its parameters:** each with its value, its expression, and the parameters that one reads.
- **Its sketch as a small picture.** The picture at an extrude shows the area that extrude fills. A
  picture is scaled to fit. For a drawing that is true to scale, use
  [dutchman-sketch-svg](../module-python-drawing/README.md). A 3D sketch is shown from the direction
  (1, -1, 1), so lengths in its picture aren't true.
- **The reason of an `unread` step,** in its place in the list, and the notes at the step they are
  about. Notes about no step are in a list of their own.

After the steps come the sheet rules, all parameters, and the bodies with their material and color.

An assembly also gets a table of its parts with how often each is used, here and in the whole
design, the place of each instance and the way it is turned, and its joints: what they join, their
axis, how they move, where they are now, and their limits. Each part in the table links to its section, and a part Dutchman could not
read has a section with the reason. `info` says `"assemblies": true`, so that Dutchman hands over
assemblies too.

## What it doesn't show

The page doesn't guess. Where the history says `null`, `not_stated`, or `unread`, the page says that
the file doesn't state it. We count picked edges and faces and say why some are not known. A bounded source account
keeps nested fields, identifiers, sketch constraints, appearance details, and stored step shapes visible.
Field names use spaces, and null values say `not stated`. Longer lists and deeper details have a notice. We draw flat parabolas and hyperbolas over their stated ranges. Sketch text is named beside the picture.

## What Dutchman is told

A step the page describes is `mapped`. An `unread` step, and a step of a kind the module has never
seen, is `dropped` with the reason, although it is in the page's list. For an assembly, the reply
covers the steps of the assembly's own history, and a note counts the steps of the parts.

## Limits and safety

One page describes at most 10,000 steps, 1,000 parts, and 32 levels of sub-assemblies, and has at most
2,000 pictures. The module reads files of at most 256 MiB each. What is past a limit is counted on the
page. All text from the design goes through one function that escapes it, control characters are
replaced, and long texts are cut. The page also tells the browser to load nothing. A part folder
that would lie outside the design's folder isn't opened.

## Make it your own

`STEP_WORDS` has one function for each step kind. It gets the operation and gives sentences, so that is
the place to change the words, to translate them, or to add a kind. Every function here copes with a
field that is missing, because [new fields and kinds can
appear](../../docs/module-history.md#rules-for-the-whole-document).

The part between `# Shared: begin` and `# Shared: end` is the geometry. It is the same text as in
[dutchman-sketch-svg](../module-python-drawing/README.md), so that each module stays one file.

[dutchman-steps-csv](../module-python/README.md) is the smaller example to begin with. Its README
also shows how to name, build, install, and list a module.

## Tests

`scripts/tests/test_module_python_report.py` runs the module on the public examples and on small
made-up histories with unknown kinds, `null`, and missing fields. Run it with
`python3 -m unittest test_module_python_report` in `scripts/tests`.

This example is licensed under Apache-2.0, like the rest of Dutchman.
