# Two examples of what a module gets

Each folder is what `dutchman module export` wrote, without `shape.step`. Both files are in
`crates/dutchman-core/tests/fixtures` and dedicated to the public domain (CC0-1.0). Their origin is in
the [README](../../../crates/dutchman-core/tests/fixtures/README.md) there.

| Folder | Source | What it shows |
|---|---|---|
| [freecad-pad-pocket-fillet](freecad-pad-pocket-fillet/history.json) | `design_history.FCStd` | A sketch with dimensions, an extrude, a cut, and a fillet. The file stores the shape before the fillet, so the picked edge is `stored`, with its curve and the two faces beside it. |
| [inventor-parameters](inventor-parameters/history.json) | `inventor_parameter_expressions.ipt` | Parameters whose expressions read each other, reference geometry, and an extrude of an area with two round holes. |

A made-up assembly of two parts is in [assembly-two-parts](assembly-two-parts/assembly.json). It
shows an `assembly.json` with a part that is `unread`, a hidden instance, a placement we could not
place, a hinge, and a joint that is `unread`. See [What a module gets for an assembly](../../module-assembly.md).

To write one again:

```sh
dutchman module export crates/dutchman-core/tests/fixtures/design_history.FCStd --out handover
```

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
