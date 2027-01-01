# dutchman-sketch-svg

An example [Dutchman](../../README.md) module in Python that draws. It is one file,
`dutchman-sketch-svg`, and needs nothing but Python 3 and its standard library. It writes one SVG
for a design: every flat sketch beside its name, true to scale, with its dimensions. Copy it when
your module needs the geometry of a sketch and not only its steps.

## Try it

You need a design Dutchman can read and Python 3.

```sh
dutchman module write part.FCStd --with ./examples/module-python-drawing/dutchman-sketch-svg
```

That writes `part.svg` beside the design. Any browser shows it. You can also run the module by hand
on a folder, such as one of the public examples here:

```sh
./examples/module-python-drawing/dutchman-sketch-svg write \
    docs/examples/module-history/inventor-parameters --out part.svg --json
```

On Windows, `--with` needs a program and not a Python file. See
[One program for each system](../module-python/README.md#one-program-for-each-system).

## What is in the drawing

- **Scale:** one unit of the SVG is 1 mm, and its width and height are in mm, so a print at 100%
  has the real size. Text grows with a large sketch, but the sketch is never scaled.
- **Curves:** lines, circles, arcs, ellipses, and splines. Lines and round curves are SVG lines and
  arcs. A spline is worked out from its degree, knots, poles, and weights, and drawn as straight
  pieces that are nowhere more than 0.01 mm from it.
- **Construction:** dashed when the file says a curve is construction. When the file doesn't say, the
  curve is solid and the text beside the sketch says so.
- **Filled areas:** what the steps fill, by the rules under
  [Profiles](../../docs/module-history.md#profiles). `areas` are each an outer boundary minus its
  holes, and `boundaries` fill the space inside an odd number of them. `curves` and walls fill
  nothing, and the text says so. A suppressed step fills its area too, and its name there says that it
  is suppressed. A browser shows that name when you point at the area.
- **Dimensions:** lengths, distances, radii, diameters, and angles, each with the name of its
  parameter. A dimension in parentheses only measures.
- **What is missing:** a curve Dutchman could not read, or that the module can't draw, is named in
  the text with the reason. So is an area that isn't closed, and a dimension without a place.

A parabola and a hyperbola are not drawn. The history's rules don't say yet what the range of such a
curve counts, and the module doesn't guess.

## How dimensions find their place

A dimension is drawn on the geometry only when the geometry has the size it states. Otherwise, or
when the file leaves open what it measures (the total length of several curves, for example), a
short line points at the first curve it names, and the text says what kind of dimension it is.

Each dimension has a list of places, nearest first. It gets the first place where its text covers
no line and no text of another dimension, and no other dimension crosses its text. Round curves and
angles go first, then the short lengths, and then the long ones outside them. A dimension that finds
no place is in the text beside the sketch. So two dimensions never cover each other. In a design with
very many curves, the module stops looking for places away from them after 20 million looks. A
dimension can then lie on a curve, but still not on another dimension.

## What Dutchman is told

A `sketch` step is `mapped` when everything in its sketch is drawn. Every other step is `dropped`
with a reason, because a drawing of sketches doesn't hold an extrude. A sketch that is drawn only in
part is `dropped` too, and its reason says what is missing.

## Limits

One drawing holds at most 500 sketches, 20,000 curves, 2,000 filled areas, and 3,000 dimensions, with
at most 150 dimensions in one sketch. A spline has at most 5,000 poles and degree 25. The module
reads files of at most 256 MiB. What is past a limit is counted in the text. Text from the design is
escaped, and control characters are replaced, so a name can't add anything to the SVG.

## Make it your own

The part between `# Shared: begin` and `# Shared: end` is the geometry: `read_shape` checks a curve,
`point_at` gives a point of it, `trace` gives a piece of it as a path, and `boundary_path` walks a
boundary. [dutchman-html-report](../module-python-report/README.md) has the same text, so that each
module stays one file. Change both, or take only what you need.

[dutchman-steps-csv](../module-python/README.md) is the smaller example to begin with. Its README
also shows how to name, build, install, and list a module.

## Tests

`scripts/tests/test_module_python_drawing.py` runs the module on the public examples and on small
made-up histories, and compares points of an arc, an ellipse, and a rational spline with worked-out
ones. Run it with `python3 -m unittest test_module_python_drawing` in `scripts/tests`.

This example is licensed under Apache-2.0, like the rest of Dutchman.
