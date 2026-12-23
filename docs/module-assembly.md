# What a module gets for an assembly

> **Draft.** `dutchman.assembly/1` isn't fixed yet, like [`dutchman.history/1`](module-history.md).

```sh
dutchman module export assembly.iam --out handover
```

`dutchman module export` writes the same folder for an assembly as for a part, plus one folder for
each distinct part and an `assembly.json`:

```text
handover/
  manifest.json      dutchman.handover/1, with "kind": "assembly"
  history.json       dutchman.history/1 of the assembly file itself
  assembly.json      dutchman.assembly/1: this page
  parts/
    part-1/          a normal handover folder: manifest.json, history.json, shape.step
    part-2/          for a sub-assembly, a folder like this one, with its own assembly.json
```

`module write` hands this folder to a module only when the module says `"assemblies": true` in
`info` (see [Modules that write](modules.md#modules-that-write)). For any other module it refuses
an assembly before it starts the module.

The [JSON schema](schemas/dutchman.assembly-1.schema.json) has every field. A made-up example is in
[examples/module-history/assembly-two-parts](examples/module-history/assembly-two-parts/assembly.json).

## The manifest

It has the fields of a part's manifest, and these differ:

| Field | Meaning |
|---|---|
| `kind` | `assembly`. A part's manifest has no `kind`. |
| `shape` | Always `null`, with `shape_missing` saying why. The shapes are in the part folders. |
| `assembly` | `assembly.json`. |
| `steps` | The steps of `history.json`, counted as for a part. |
| `parts`, `instances` | `total`, and how many of them are `unread`. |

## `history.json`

The `history.json` of the folder is the history of the assembly file itself, read as for a part.
Formats that keep one history for the whole design (several Fusion and SolidWorks files do) hold
every step there, including steps that belong to the parts.

A part's own `history.json` holds only steps we know belong to that part. A part read from a file
of its own (an Inventor `.ipt`, for example) has that file's history. A part cut out of the
assembly's file shares the whole design's history, so we don't know which steps are its own. Its
`history.json` has `"state": "none"`, a plain `reason`, and no steps, sketches, or parameters; its
bodies and its `shape.step` are there. Its row in `assembly.json` has `history_withheld` with the
same reason. Rebuild such a part from its shape, or find its steps in the history of the folder
above.

## `assembly.json`

| Field | Meaning |
|---|---|
| `schema`, `name`, `source`, `units` | As in the history: lengths in millimeters, angles in radians. |
| `parts` | The distinct parts. Parts that come from one source (the same `identity`) share one folder and one entry. |
| `instances` | Every placement of a part, in the assembly's order, and then every placement the file records that we could not place. |
| `own_part` | The part that holds the assembly's own loose bodies, or `null`. |
| `held` | Instances the source holds where they are (a Fusion design's own root component, for example). Each entry is a path of instance ids: the first is in this `assembly.json`, and each next one is in the `assembly.json` of the part folder the one before uses. A path whose ids don't each name one instance is left out. |
| `held_in_source` | How many held paths the file records, so you can tell when `held` has fewer. |
| `joints` | Always `not_described`. Joints aren't handed over yet. |
| `joints_in_source` | How many joints the file records, so you can tell that some exist. |

### A part

| Field | Meaning |
|---|---|
| `id` | `part-N`. Compare it, but don't take it apart. |
| `name`, `definition`, `identity` | What the source calls it, the component definition it was built from, and what identifies its source. `null` when not stated. |
| `kind` | `part`, or `assembly` for a sub-assembly. |
| `state` | `handed_over`, or `unread`. |
| `folder` | The part's folder, relative to this folder. `null` when `unread`. |
| `steps` | `total` and `unread`, as in the part's manifest. |
| `history_withheld` | `null` when the part's `history.json` is its own. Else why it holds no steps (see above). |
| `reason` | Why it is `unread`, ready to show to a person. |

A part we can't hand over stays in the list. It has no folder, and the instances that use it stay
too.

### An instance

| Field | Meaning |
|---|---|
| `id` | `instance-N`, or `left-out-N` for a placement we could not place. |
| `name` | The occurrence's name in the source, or `null`. |
| `part` | The `id` of the part it uses, or `null`. |
| `visible` | `false` when the source hides or suppresses the occurrence, or hides every body of its part. It is placed all the same. |
| `state` | `placed`, or `unread`. |
| `placement` | Only when `placed`: the part's `origin`, `x_axis`, `y_axis`, and `z_axis` in the assembly that holds the instance. Lengths in millimeters. |
| `mirrored` | `true` when the three axes are left-handed. They are given as stored. |
| `reason` | Why it is `unread`: the file doesn't state where the part is, the placement is scaled or sheared, or the file could not be read. |
| `file`, `stage` | Only on `left-out-N`: the part's file name when the source names one, and where in reading it was lost. |

A placement is where the part is now. When the source has joints that move parts, that is where
the joints put them. The placements of a sub-assembly's instances are in the sub-assembly's own
folder, and are relative to it. To find a part in the world, multiply the placements down the tree.

## What it doesn't do

- Joints and motion. `joints` is `not_described`.
- Which step belongs to which part, when the source keeps one history for the whole design. Such
  parts have no history here, and the whole history stays in the root `history.json`.
- `module write` counts the steps of the root `history.json` only, and says so in a note. A module
  that takes assemblies reports on the part folders itself.
- Very large assemblies. One export writes at most 1,000 part folders and places at most 100,000
  instances, counted over all levels, and it nests at most 32 levels. A part past the cap stays in
  the list as `unread` with a reason and has no folder, and an instance past it stays as `unread`
  with no placement. The instances of the top assembly are counted first.
- Which module takes an assembly is the module's say: `module check` hands a part, not an
  assembly, and the `design_history` tool of the MCP server refuses an assembly, as it has no one
  history to give.
