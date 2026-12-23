# The history a module gets

> **Draft.** `dutchman.history/1` isn't fixed yet, and Dutchman doesn't run modules that write
> yet. This page is for comments in [#1999](https://github.com/dutchman-cad/dutchman/issues/1999).

A module that writes gets a folder. To see it for a design of your own:

```sh
dutchman module export part.FCStd --out handover
```

| File | What it is |
|---|---|
| `manifest.json` | `dutchman.handover/1`: the design's name, its source format, the units, and the names of the other two files. |
| `history.json` | `dutchman.history/1`: the steps, sketches, parameters, and bodies. This page. |
| `shape.step` | The final exact shape. `shape` in the manifest is `null` when the design has none, and `shape_missing` says why. |

The [JSON schema](schemas/dutchman.history-1.schema.json) has every field. Two examples made from
public files are in [examples/module-history](examples/module-history/README.md).

## Rules for the whole document

- **Units:** every length is in millimeters and every angle in radians, whatever the source used.
  `units` says so once, in the manifest and in the history.
- **Points and directions** are plain arrays: `[x, y, z]` in the model, `[x, y]` in a sketch.
  Directions in the model have length 1. Everything is right-handed.
- **Ids** are text. Compare them, but don't take them apart. The same file gives the same ids with
  the same Dutchman version.
- **What we don't know, we say.** It is `null`, `"no"`, `"not_stated"`, or `unread` with a reason.
- **What was assumed is in `notes`.** Some files allow more than one reading. The reader then takes
  the likely one and reports it, so read the [notes](#notes) before you trust a value blindly.
- **New fields and kinds can appear** within version 1. Ignore a field you don't know, and treat a
  `kind` you don't know like `unread`.

## State

| `state` | Meaning |
|---|---|
| `read` | Every step is described. |
| `partial` | At least one step is `unread`. |
| `none` | There are no steps. `reason` says why: the file holds no history, or we can't put it in order yet. |

## Steps

`steps` has every step of the source's timeline, in the source's order. That includes steps we
can't read, suppressed steps, and steps after the point the source was rolled back to.

| Field | Meaning |
|---|---|
| `id`, `name` | The step's id, and its name in the source. |
| `suppressed` | `true`, `false`, or `null` when the file doesn't state it. |
| `rolled_back` | The source had rolled its timeline back to before this step, so the final shape doesn't include it. |
| `part_of` | Only on a sketch the source keeps inside another step: that step's id. It comes right before it. |
| `component` | The component the step belongs to, when the file has several. |
| `uses` | The earlier steps this one refers to, as far as we know them. |
| `uses_parameters` | The parameters its sizes are bound to. |
| `bodies_before` | The bodies just before this step, when the file stores that shape. |
| `makes` | The bodies this step makes or changes, when we know them. |
| `operation` | What the step does. |

`operation.kind` is one of:

| Kind | What it is |
|---|---|
| `sketch` | Names an entry in `sketches`. |
| `extrude`, `revolve`, `fillet`, `chamfer`, `hole`, `shell` | See below. |
| `combine`, `split_body`, `move_bodies`, `delete_bodies` | See [Steps on whole bodies](#steps-on-whole-bodies). |
| `box`, `cylinder`, `cone`, `sphere`, `torus` | A ready-made solid with its sizes and its position. |
| `plane`, `axis`, `point` | Reference geometry, where it ended up. |
| `stored_shape` | An imported or copied body. It has no recipe. |
| `no_shape` | The step changes no shape, such as a folder or a joint. |
| `unread` | We can't describe this step yet. `reason` says why, ready to show to a person. `source_kind` is a label for logs, and it can change. |

An `unread` step usually means that you can't rebuild anything after it either. Compare with
`shape.step` before you trust a partial history.

### Sizes

Each size carries its value, its unit, and the parameter behind it when there is one:

```json
{"value": 5.0, "unit": "mm", "parameter": "…", "factor": 0.5}
```

`value` = `factor` × the parameter's value. `factor` is left out when it is 1. A missing
`parameter` means that the file has a plain number there, or that we don't know the parameter.

### What happens to which bodies

`effect.result` is `new_body`, `join`, `cut`, `intersect`, or `not_stated`. Each one except
`new_body` also has `effect.bodies`:

- `{"stated": "all"}`: every body there is at that step.
- `{"stated": "listed", "ids": […]}`: only these bodies.
- `{"stated": "unread"}`: the file names bodies, but we can't tell which ones yet.
- `{"stated": "no"}`: the file doesn't state them.

For the last two: in a file with only one component, a single body in `bodies_before` can only be
that one. With several components it isn't certain, because a step can change a body of another
component.

### Steps on whole bodies

Everywhere below, a set of bodies is `{"stated": …}` as in [What happens to which bodies](#what-happens-to-which-bodies):
`all`, `listed` with `ids`, `unread` (the file names bodies we can't identify), or `no` (the file names
none). The ids are the ones in `bodies_before`.

- **`combine`** has `operation` (`join`, `cut`, or `intersect`), `target` (the body that keeps its identity
  in the result), `tools`, and `keep_tools`: `true` when the tools are still there afterward.
- **`split_body`** has `bodies` (what is cut) and `tool`: a `plane` (`step` is the step of that plane), `bodies`,
  `faces`, or a `sketch`. The tool is never extended past its edges. `pieces_kept` is always `not_stated`,
  which means the file doesn't say which pieces stay. A split that states the kept pieces is `unread`.
- **`move_bodies`** has `bodies`, `copy`, and `motion`: `translate` by the vector `by`, or `rotate`
  right-handed about `axis` by `angle`. A move changes the bodies themselves. With `copy: true`, the originals
  stay and `copies` new ones appear, and copy k (k from 1 to `copies`) has the motion applied k times. A
  motion that turns and also shifts is `unread`, and so is a scale.
- **`delete_bodies`** has `bodies` and `removes`: `selected` (those bodies are removed), `all_unselected`
  (every other body is removed), or `not_stated`.

### Extrude and revolve

- `direction` is the way the extrusion goes, already turned around if the source reverses it. It's
  `null` when the profile is a face of the body instead of a sketch: use the direction the face looks.
- `first` runs along `direction`, and `second` against it. Without `second`, it goes one way only.
- `symmetric: true` means the source has one size for both ways. `first` and `second` each have
  their half.
- An extrusion ends at a `distance`, `through_all`, at the `next` face, or at a `face`, `plane`, or
  `point`. `taper` is positive when the section grows on the way.
- `start` is the sketch plane (`profile`), an `offset` from it along the sketch's normal, or a
  `face` or `plane`.
- A revolve turns right-handed around `axis` for `first`, and the other way for `second`.

### Fillet and chamfer

Each entry of `sets` has its own `edges` and `size`. With `along_tangent_edges`, the source also
runs on along every edge that continues a picked one smoothly.

We hand over fillets and chamfers even when we couldn't find their edges. Each edge says how well
it is known.

### Hole

`places` has the point where each hole starts and the direction it is drilled in. When the source
names a face it starts on, `start_faces` has it, and the depth counts from there. `end`, `head`, and
`bottom` give the depth, a counterbore or countersink, and the shape of the bottom.
`depth_includes_cone` says whether the depth goes to the tip of the cone.

## Picked edges and faces

| `known` | Meaning | What you get |
|---|---|---|
| `stored` | We found it on the shape the file stores from just before this step. | Its geometry as it was there. |
| `described` | The file stores no such shape, or the edge isn't on it, but the pick says something about itself. | The `edge` fields the pick has, and a `reason`. |
| `no` | We don't know which one it is. | A `reason`. |

**An edge** has its `curve` with the range it covers (`from` and `to`), the `start` point at `from`
and the `end` point at `to`, a `middle` point on the edge between them, the `direction` from start
to end at that point, and the `faces` beside it. A `described` edge has only some of these. When
all we know of it is the line it lies on, its curve is an `infinite_line`.

**A face** has its `surface`, its `body`, and a `point` on it. `point_on` is `inside` when the point
is inside the face, and `border` when it's on one of its edges. We find an inside point for flat
faces only.

- A plane's `normal` points out of the body.
- A curved surface has `material`: `inside` for a shaft, `outside` for a hole.

## Sketches

- `plane` has the origin, the axes, and the normal in the model. It's `null` when the file doesn't
  give the sketch a position.
- `curves` has every curve. `construction` is `true` for the ones that bound nothing, and `null` when
  the file doesn't say.
- `constraints` has each constraint and dimension, also the ones we can't describe: those are
  `unread`, with a `source_kind`. `on` lists what it acts on: a `curve` (which can be a point), one
  of its points (`"at": "start"`, `"end"`, or `"center"`), or the sketch's `origin`, `x_axis`, or
  `y_axis`. A `symmetric` constraint lists the two sides first and then what they mirror about. A `length` over
  several curves is their total. A dimension has its
  `value` right there. `drives: false` marks one that only measures.

### Where a piece of a curve begins and ends

`from` and `to` measure along the curve, in sketches and on edges in the model alike:

| Curve | What `from` and `to` are |
|---|---|
| Line | A fraction: 0 at `start`, 1 at `end`. |
| Circle, arc | Radians, counterclockwise from the sketch's x axis. In the model, from the curve's `x_axis`, right-handed around its `axis`. A full circle is 0 to 2π. `to` can be above 2π when the piece crosses the x axis. |
| Ellipse | Radians, but it's the ellipse's own parameter: `center + major × cos(t) + minor × sin(t)`. That isn't the angle you'd measure from the center. |
| Spline | The value in `knots`. |

`from` is always below `to`.

### Profiles

A profile's boundary is a list of pieces in walking order. Each one names its `curve`, its range,
and the points where it starts and ends when you walk it. `reversed: true` means you walk it from
`to` to `from`.

**Outer boundaries run counterclockwise and holes run clockwise**, seen with the sketch's normal
pointing at you. We turn them around if the source has them the other way.

| `profile.kind` | What is filled |
|---|---|
| `areas` | Each area is its `outer` boundary minus its `holes`. |
| `boundaries` | The space inside an odd number of the boundaries, so a boundary inside another one is a hole. All of them run counterclockwise here. |
| `curves` | Single curves the source picked. Closing them is up to you. |
| `faces` | Faces of the body instead of a sketch. |

## Notes

`notes` lists what was assumed, approximated, or left out while the file was read:

| Field | Meaning |
|---|---|
| `severity` | `info`, `degraded`, or `dropped`. |
| `message` | What happened, for a person to read. |
| `code` | A stable name for this kind of note, when it has one. Many codes for an assumption end in `-assumed`. |
| `steps` | The steps it is about, when it names any. |
| `about` | Otherwise, what it is about in the source's words. |

A note without `steps` is about the file, a component, a sketch, or something else, so it can matter
for any step.

## What you'll find in practice

We counted this in 50 public Fusion designs and in 59 FreeCAD files, most of them small test files.
Other formats differ.

| Field | Fusion | FreeCAD |
|---|---|---|
| `bodies_before`, picked edges as `stored` | Usual: there is a stored shape before about 5 of 6 extrudes, fillets, and chamfers. | Rare in these files: 4 of 59 store a shape between steps. Otherwise the edge is `no`. |
| Picked edges as `described` | Sometimes. | Never today: the file says nothing about the edge's shape. |
| `makes` | Sometimes. | Rarely. |
| `suppressed` | Usually stated. | Often `null`. |
| The parameter behind a size | Nearly always. | Usual for extrudes and sketch dimensions, not always for fillets and chamfers. |
| `effect.bodies` | Often `listed`, otherwise `unread`. | `no`. |
| `effect.bodies` as `all` | Never seen. | Never seen. |
| `profile.kind` | Mostly `areas`. | Mostly `boundaries` with `whole_sketch`. |
| Extrudes that end at a face, plane, or point | About 1 in 5. | Not seen. |
| `taper` | Not seen. | Rare. |

Holes are rare in both. The ones we saw had plain heads or a countersink.

## Not in version 1 yet

These stay in the list as `unread`: lofts, sweeps, patterns, mirrors, drafts, sheet metal, thin extrusions,
splits of faces, scales of bodies, tapered holes, fillets with a changing radius, and 3D sketches. A thread on a
hole says `not_described`. Assemblies aren't handed over yet.

## Questions for module authors

1. Is one body per id enough for you, or do you need to know which solid in `shape.step` belongs to
   which entry in `bodies`?
2. For a chamfer with two different sizes: which face does your program measure the first one on?
3. Which of the missing steps should come first?
