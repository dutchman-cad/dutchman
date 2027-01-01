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

To test a module that takes assemblies, use [`module check`](modules.md#check-a-module-you-wrote). It
hands the module a small made-up assembly, or your own with `--file`, and then one that holds a
sub-assembly.

If your program can't hold something in the assembly, such as a sub-assembly or one kind of joint,
write the rest. Say in [`notes`](modules.md#write-folder---out-file---json) what you left out, and
answer `"ok": true`. Answer `"ok": false` only when there is nothing you can write.

The [rules for the whole document](module-history.md#rules-for-the-whole-document) of the history
apply here too: new fields can appear within version 1, so ignore a field you don't know.

An assistant can read the same through the MCP tools `assembly_structure` and `assembly_part_history`
(see [the MCP server](mcp.md#read-an-assembly)).

The [JSON schema](schemas/dutchman.assembly-1.schema.json) has every field. A made-up example is in
[examples/module-history/assembly-two-parts](examples/module-history/assembly-two-parts/assembly.json).
[`examples/module-python-parts`](../examples/module-python-parts/README.md) is a small module that reads
all of this and writes a parts list.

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
`history.json` has `"state": "none"`, a plain `reason`, and no steps, sketches, sheet rules, or
parameters; its bodies and its `shape.step` are there. Its row in `assembly.json` has `history_withheld` with the
same reason. Rebuild such a part from its shape, or find its steps in the history of the folder
above.

What was assumed or left out while the files were read is only in the `notes` of the root folder's
`history.json`, also what is about a part from a file of its own. `about` then starts with that file's
name.

## `assembly.json`

| Field | Meaning |
|---|---|
| `schema`, `name`, `source`, `units` | As in the history: lengths in millimeters, angles in radians. |
| `parts` | The distinct parts. Parts that come from one source (the same `identity`) share one folder and one entry. |
| `instances` | Every placement of a part, in the assembly's order, and then every placement the file records that we could not place. |
| `own_part` | The part that holds the assembly's own loose bodies, or `null`. |
| `held` | Instances the source holds where they are (a Fusion design's own root component, for example). Each entry is a path of instance ids: the first is in this `assembly.json`, and each next one is in the `assembly.json` of the part folder the one before uses. A path whose ids don't each name one instance is left out. |
| `held_in_source` | How many held paths the file records, so you can tell when `held` has fewer. |
| `joints` | `in_joint_list` when `joint_list` has joints. `not_described` when we found none. That doesn't prove the file has none: we don't find the constraints of every format. |
| `joints_in_source` | How many joints we found, which is the length of `joint_list`. |
| `joint_list` | Every joint we found, also the ones we can't describe. See [A joint](#a-joint). |
| `grounded` | Instances that a joint fixes to the ground, as paths like those in `held`. The ones in `held` are fixed too. |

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

### A joint

```json
{"id": "joint-1", "source_id": "…", "name": "Hinge", "type": "revolute",
 "suppressed": false, "locked": null, "state": "described",
 "first": {"instance": ["instance-1"],
           "frame": {"origin": [30, 0, 0], "axis": [0, 0, 1], "second_direction": [1, 0, 0]}},
 "second": {"instance": ["instance-2"],
            "frame": {"origin": [30, 0, 0], "axis": [0, 0, -1], "second_direction": [1, 0, 0]}},
 "position": {"turn": 0.0}, "limits": {"turn": {"min": -0.5, "max": 1.5}}}
```

| Field | Meaning |
|---|---|
| `id` | `joint-N`, in the order of the list. |
| `source_id`, `name` | The joint's id and name in the source, or `null`. A joint that comes with a design inserted more than once is listed for each copy, with the same `source_id`. |
| `type` | `rigid`, `revolute`, `slider`, `cylindrical`, `pin_slot`, `planar`, `ball`, or `ground`. `null` when we have no word for it. |
| `suppressed` | `true` or `false`, or `null` when the file doesn't say. |
| `locked` | Always `null` today: we don't read whether a joint is locked. |
| `state` | `described`, or `unread` with a `reason`. An `unread` joint has none of the fields below. |
| `first`, `second` | The two sides. `instance` is a path like those in `held`, and an empty path is the assembly itself. `frame` is the joint's frame on that side, in the space of this assembly and where the part is now. |
| `slide_direction` | Only on a `pin_slot`: the way its slot runs. |
| `position` | Where each free motion is now (see below). `null` for `rigid` and `ball`, and for a suppressed joint that doesn't hold its parts. |
| `limits` | `turn` and `slide`, each with the `min` and `max` the file states. A bound that is missing isn't stated. |
| `rest_position` | `not_described`, only when the file states one. |

What may move, and how `position` measures it from the two frames:

| `type` | Free motion | `position` |
|---|---|---|
| `rigid` | None. Keep the two parts as they are placed. | `null` |
| `revolute` | Turns about `axis`. | `turn` |
| `slider` | Slides along `axis`. | `slide` |
| `cylindrical` | Turns about `axis` and slides along it. | `turn`, `slide` |
| `pin_slot` | Turns about `axis` and slides along `slide_direction`. | `turn`, `slide` |
| `planar` | Slides in the plane across `axis` and turns about it. | `turn`, `shift` |
| `ball` | Turns every way about `origin`. | `null` |
| `ground` | None. `second` is fixed to the assembly. It has no frames. | Not there. |

- `turn` is the angle from the first `second_direction` to the second one, right-handed about the
  first `axis`. `slide` is how far the second `origin` is from the first, along the first `axis`
  (or along `slide_direction`). `shift` is the same along the first `second_direction` and along
  `axis` × `second_direction`. Limits count the same way.
- The two axes are parallel, and they point the same way or opposite ways.
- The two frames can be apart in a way the joint doesn't let them move, such as along the axis of a
  `revolute`. That distance stays as it is.
- The joints of a sub-assembly that comes from the same file are in the list of the assembly that
  file describes, with longer paths. A sub-assembly from a file of its own has its own list.

A joint is `unread` when it can't be stated exactly: for example, a gear or a tangent mate, limits
together with an offset on the same motion, slide limits between frames whose axes point the same way
(we can't say yet which way they count), a part that is mirrored or whose place we don't know,
or parts that are not placed where the joint holds them. For Inventor, SolidWorks, and Solid Edge
assemblies we don't read joints yet, so the ones we find are all `unread`.

### Onshape mates

Each mate is one joint, also a kind that `convert` doesn't write yet. A fastened mate is `rigid`.
Each frame is the mate connector's solved frame as the bundle stores it, on its own part: `axis` is
its z axis and `second_direction` its x axis. A part that the root assembly fixes is a `ground`
joint. A part or sub-assembly we can't fix that way is an `unread` one.

A mate is `unread` when it has an offset or a value we can't read. It is also `unread` when its
limits aren't the same on both sides of zero (-30° to 30° is), because we can't say yet which way
Onshape counts them. Mate groups, mate relations, mate connectors on their own, and other types of
mate, such as tangent, are listed as `unread`.

## What it doesn't do

- Joints with a motion that drives them, contacts, and links between joints. Such joints are `unread`.
- Which step belongs to which part, when the source keeps one history for the whole design. Such
  parts have no history here, and the whole history stays in the root `history.json`.
- `module write` counts the steps of the root `history.json` only, and says so in a note. A module
  that takes assemblies reports on the part folders itself.
- Very large assemblies. One export writes at most 1,000 part folders and places at most 100,000
  instances, counted over all levels, and it nests at most 32 levels. A part past the cap stays in
  the list as `unread` with a reason and has no folder, and an instance past it stays as `unread`
  with no placement. The instances of the top assembly are counted first.
- Components that SolidWorks suppresses. SolidWorks doesn't load them, so they are not in `instances`. The
  `history.json` of the root folder has a `dropped` note that names each one.
- The `design_history` tool of the MCP server refuses an assembly, as it has no one history to give.
  `assembly_structure` and `assembly_part_history` are the tools for one.
