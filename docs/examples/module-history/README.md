# Examples of what a module gets

Each folder is one [handover](../../module-history.md): a `manifest.json` and a `history.json`, and for an
assembly also an `assembly.json`. Use them to learn the format, and to test a module when you have no design
files. The [guide for module authors](../../module-tutorial.md) shows how.

Two folders are exported from real files. All the others are **written by hand**, with round numbers, to
show every kind of step.

## Exported from a file

Each folder is what `dutchman module export` wrote, without `shape.step`. Both files are in
`crates/dutchman-core/tests/fixtures` and dedicated to the public domain (CC0-1.0). Their origin is in
the [README](../../../crates/dutchman-core/tests/fixtures/README.md) there.

| Folder | Source | What it shows |
|---|---|---|
| [freecad-pad-pocket-fillet](freecad-pad-pocket-fillet/history.json) | `design_history.FCStd` | A sketch with dimensions, an extrude, a cut, and a fillet. The file stores the shape before the fillet, so the picked edge is `stored`, with its curve and the two faces beside it. |
| [inventor-parameters](inventor-parameters/history.json) | `inventor_parameter_expressions.ipt` | Parameters whose expressions read each other, reference geometry, and an extrude of an area with two round holes. |

A made-up assembly of two parts is in [assembly-two-parts](assembly-two-parts/assembly.json). It
shows an `assembly.json` with a part that is `unread`, a hidden instance, a placement we could not
place, a hinge, and a joint that is `unread`, and a `history.json` with two steps of the assembly's
own. [`module check`](../../modules.md#check-a-module-you-wrote) hands it to a module that takes
assemblies. See [What a module gets for an assembly](../../module-assembly.md).

To write one again:

```sh
dutchman module export crates/dutchman-core/tests/fixtures/design_history.FCStd --out handover
```

## Written by hand

They are not exported, and no CAD program made them. Each `history.json` says so in its first note, with the
code `example/written-by-hand`. Its source format is `handwritten_example`, which is not a format Dutchman
reads, and the manifest's `dutchman` is `0.0.0`. None has a `shape.step`, so `shape` is `null`.

| Folder | What it shows |
|---|---|
| [sketch-curves](sketch-curves/history.json) | Every curve and every constraint of a flat sketch, a sketch on a tilted plane, and a `plane`, an `axis`, and a `point`. |
| [sketch-3d](sketch-3d/history.json) | The curves and constraints of a 3D sketch. |
| [extrude-ends](extrude-ends/history.json) | Every start, end, and profile of an extrude, both ways, with a taper, as a surface, and two sketches in one step (`sweeps_together`). |
| [revolves-and-primitives](revolves-and-primitives/history.json) | Full, symmetric, and up-to-next revolves, and `box`, `cylinder`, `cone`, `sphere`, and `torus`. |
| [thin-walls](thin-walls/history.json) | `thin_extrude` and `thin_revolve` with each form of wall. |
| [holes-and-threads](holes-and-threads/history.json) | Plain, counterbored, countersunk, and threaded holes, and `thread` steps on a stud and in bores. |
| [fillet-chamfer-shell-draft](fillet-chamfer-shell-draft/history.json) | Every size of a fillet and a chamfer, a changing radius, a draft, a shell, and edges that are only `described`. |
| [patterns-and-mirrors](patterns-and-mirrors/history.json) | `linear`, `circular`, and `path` patterns of steps, bodies, and faces, with each form of spacing, and mirrors. |
| [pattern-arms](pattern-arms/history.json) | Layouts with arms, stages, points, and a table. |
| [loft-sweep-coil](loft-sweep-coil/history.json) | Lofts, sweeps round a corner, coils of each section, and a sketch swept along a helix. |
| [sheet-metal](sheet-metal/history.json) | Every sheet-metal step, each form of hem, and two sheet rules. |
| [whole-bodies](whole-bodies/history.json) | Bodies joined, cut, split, moved, copied, and deleted, imported bodies, and a body with colors and a material. |
| [face-steps](face-steps/history.json) | Faces moved, offset, deleted, replaced, and split, on every form of surface. |
| [unread-and-null](unread-and-null/history.json) | The hard part of a reader: `unread` steps, curves, and constraints, picks that are not known, and `null` in every place that allows it. |
| [unknown-kinds](unknown-kinds/history.json) | A file from an imagined later version, with fields and kinds that start with `future_`. |
| [assembly-joints-and-nulls](assembly-joints-and-nulls/assembly.json) | An assembly with every type of joint, a sub-assembly, a mirrored part, and `null` in every place that allows it. |
| [assembly-two-parts](assembly-two-parts/assembly.json) | A small assembly with a part that is `unread`, a hidden instance, a placement we could not place, a hinge, and a joint that is `unread`. It is made up too, but has no note that says so. |

See [What a module gets for an assembly](../../module-assembly.md) for the last two.

- `unknown-kinds` doesn't follow the schema, on purpose. A later version of Dutchman can add
  [fields and kinds](../../module-history.md#rules-for-the-whole-document), and a module has to go on working.
- They show the form of each step. A step can be there only for its form, such as a face that is deleted but
  was never made, so not every example can be rebuilt to the end.
- `bodies_before` and picks that are `stored` are there as if the file stored a shape before each step. Many
  files don't: see [What you'll find in practice](../../module-history.md#what-youll-find-in-practice).

### Volumes to compare with

There is no exact shape to compare with, but these bodies are simple enough to work out by hand. If your
module rebuilds them, compare the volume.

| Example | Body | Volume in mm³ |
|---|---|---|
| `extrude-ends` | `body-1`, after the step "Keep what is inside" | 17,400 + 280π ≈ 18,279.65 |
| `revolves-and-primitives` | `body-1`, after the step "Notch, half to each side" | 1,455π ≈ 4,571.02 |
| `revolves-and-primitives` | `body-2`, the box | 6,000 |
| `revolves-and-primitives` | `body-3`, half a cylinder | 250π ≈ 785.40 |
| `revolves-and-primitives` | `body-4`, the cone | 700π ≈ 2,199.11 |
| `revolves-and-primitives` | `body-5`, the sphere | 288π ≈ 904.78 |
| `revolves-and-primitives` | `body-6`, the torus | 1,000π² ≈ 9,869.60 |
| `thin-walls` | `body-1`, the tube | 880π ≈ 2,764.60 |
| `patterns-and-mirrors` | `body-1`, the plate | 30,000 + 440π ≈ 31,382.30 |
| `loft-sweep-coil` | `body-1`, the two lofts | 8,000 |
| `fillet-chamfer-shell-draft` | `body-5`, the shell | 1,952 |

## The check

`scripts/tests/test_module_examples.py` checks every folder against the [schemas](../../schemas/) and the
rules a schema can't say: ids that name something, steps in order, directions of length 1, and boundaries
that close. It fails when a `kind` in a schema has no example. It needs only Python 3.8 or newer:

```sh
python3 -m unittest discover -s scripts/tests -p test_module_examples.py -v
```

When you add a kind to a schema, add it to a folder here too, and put a new folder in the table above.

## A step we can't read

It stays in the list, in its place:

```json
{
  "id": "onshape:model:feature#Custom%20feature",
  "name": "Custom feature",
  "suppressed": null,
  "rolled_back": false,
  "operation": {
    "kind": "unread",
    "source_kind": "onshape:fixtureCustom",
    "reason": "the source states only its own kind (\"onshape:fixtureCustom\")"
  }
}
```

## An edge we couldn't find

A fillet whose edge we don't know still has its size, so a module can look for the edge itself:

```json
{
  "of": "edge",
  "known": "no",
  "reason": "the file stores no shape from before this step"
}
```
