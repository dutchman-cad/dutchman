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

An assistant can read the same history through the MCP tool `design_history`, whole, by a range of
steps, or as a summary (see [the MCP server](mcp.md#modules-list-them-read-a-history-write-with-one)).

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
| `sketch_3d` | Names an entry in `sketches_3d`. See [3D sketches](#3d-sketches). |
| `extrude`, `revolve`, `fillet`, `chamfer`, `hole`, `shell` | See below. |
| `thread` | A thread on a face that no hole step makes. See [Threads](#threads). |
| `pattern`, `mirror` | See [Pattern and mirror](#pattern-and-mirror). |
| `sheet_base`, `sheet_edge_flange`, `sheet_contour_flange`, `sheet_attached_plate`, `sheet_bend`, `sheet_corner`, `sheet_hem` | See [Sheet metal](#sheet-metal). |
| `combine`, `split_body`, `move_bodies`, `delete_bodies` | See [Steps on whole bodies](#steps-on-whole-bodies). |
| `move_faces`, `offset_faces`, `delete_faces`, `replace_faces`, `split_faces` | See [Steps on faces](#steps-on-faces). |
| `thin_extrude`, `thin_revolve`, `variable_fillet` | An `extrude`, `revolve`, or `fillet` with a wall or a changing radius. See [Walls and changing radii](#walls-and-changing-radii). |
| `draft` | Faces tilted about a neutral plane. See below. |
| `sweeps_together` | One step that extrudes or revolves several sketches. See [Extrude and revolve](#extrude-and-revolve). |
| `loft`, `sweep`, `coil`, `helical_sweep` | See [Loft, sweep, and coil](#loft-sweep-and-coil). |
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

A step whose file doesn't state which body it joins has `not_stated` and `bodies` `no`, also where our own
conversion starts a new body and checks it against the finished shape.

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

### Steps on faces

`faces` lists the picked faces, each with [how it is known](#picked-edges-and-faces). A step is `unread` when
nothing is known about any of its faces. When only some are unknown, the step is handed over and those faces say
`no`, so check every pick before you rebuild.

- **`move_faces`** moves `faces` rigidly by `motions`, applied in the order of the list: `translate` by
  `distance` along `direction` (length 1; a negative distance goes against it), or `rotate` right-handed about
  `axis` by `angle`. Directions and axes are fixed in the model and don't move along with the faces.
- **`offset_faces`** has `sets`, each with its `faces` and one `distance`. Every point of a face moves by that
  distance along the face's outward normal. A negative distance goes into the body, so an offset of 1 makes a
  shaft 1 mm larger in radius and a hole 1 mm smaller.
- **`delete_faces`** removes `faces`. `gap.kind` says what becomes of the opening: `left_open` (the result is a
  surface), `neighbors_extended` (the faces around it are extended until they meet), `new_face` (one new face
  closes it, `tangent` to its neighbors, meeting them at an angle with `false`, or `null` when that isn't
  stated), or `not_stated`.
- **`replace_faces`** puts the faces of `replacement` in the place of `faces`.
- **`split_faces`** divides `faces` where `tool` crosses them. The body keeps its shape and only gets more faces,
  and all pieces stay. The tool is a `plane` (`step` is the step of that plane), `bodies`, `faces`, a whole
  `sketch`, or some `curves` of one. With `tool_extended`, the cut runs on past the tool's own edges until it
  divides the faces. A `plane` always cuts as a whole plane. How a sketch reaches a face it doesn't touch isn't
  stated.

The source doesn't state how the neighbors of moved, offset, or replaced faces follow. Extending and trimming
them until they meet is the usual way, and `shape.step` shows what came out. A move that also scales or is
only given as a matrix, an offset that makes a new body, and a step with settings we don't read are `unread`.
`source_options` lists the names of settings that the source keeps with the step but that don't change its result.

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
- **`sweeps_together`** is one step of the source that sweeps several sketches with one extent. `sweeps`
  lists a whole `extrude` or `revolve` for each, to apply in order. It makes one body: when the first one
  is a `new_body`, a later `join` joins that body.

An extrusion or revolve is `unread` when its open profile takes the material to one side, the way its
taper runs or whether its holes taper isn't stated, it continues the face it ends at past its edges,
or its end offset is measured square to that face.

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

A tapered bore is `unread`. The design states its angle, and that a positive angle narrows the bore toward
the bottom, but not at which end the stated diameter is measured, and the bore can't be rebuilt without it.
A design that states the end will be handed over as its own kind, `tapered_hole`, and never as an extra
field of `hole`: a reader of this draft takes an unknown kind as `unread` instead of drilling a straight hole.

### Threads

A `hole` with a thread has `thread: "not_described"`, as before, and `thread_spec`, which describes it. A reader that only
knows `thread` still learns that there is one. The hole's own sizes don't change: `diameter` is the bore as the
source states it.

A **`thread`** step threads `faces`, the shaft or the bore, and has the same `thread_spec`. A source can keep the thread
of a hole as a step of its own after the hole, and then `faces` has the wall of that hole.

| `thread_spec` field | Meaning |
|---|---|
| `standard`, `designation`, `class` | The standard, the size as the source writes it (such as `M10x1.5`), and the tolerance class or fit. |
| `fastener` | The kind of fastener the size is for, when the source names one. |
| `major_diameter`, `minor_diameter`, `pitch_diameter`, `pitch` | The sizes the source states. They are sizes of the thread and not of the face it's on. |
| `hand` | `right` or `left`. |
| `modeled` | `true` when the body has the real grooves, and `false` when the thread is only a note on a smooth face. |
| `internal` | `true` in a hole, `false` on a shaft. For a `thread` step we read it from the stored face. |
| `length` | `full` (the whole face, or the whole depth of the hole), a `distance`, `to_faces` with an `offset` (which side of the faces a positive offset lies on isn't stated), or `standard_rule` (the source takes the length from the standard and doesn't state the number). |
| `starts_at` | Where a `distance` counts from: `hole_start` is where the depth of the hole counts from too, and `picks` are the edges or faces the source names. A hole says `not_stated` when the file doesn't state everything about it, because an offset start can be what's missing. |

`null` and `not_stated` mean that the source states nothing. We don't look sizes up in a table of the standard, so an
M10 thread can have a `designation` and no `pitch`. When the source states something that we can't read, the
field is `null`, or `not_described` for the `length`, and `not_read` names it.

A thread step is `unread` when nothing is known about its faces. `source_options` lists the names of the source's own
options and settings that we keep without reading them.

### Pattern and mirror

`repeats` says what is repeated: `steps` (the listed earlier steps, so each copy does again what
they did), `bodies` (whole bodies, by id), or `faces` (picked faces, as in a fillet's edges).
`result` says what the copies do to the bodies:

| `result` | Meaning |
|---|---|
| `as_seed_steps` | Each copy does what its seed step does: it adds, joins, or cuts. |
| `merged_with_seed` | Copies of bodies join the body they came from. |
| `new_bodies` | Copies of bodies are bodies of their own. |
| `faces_repeated_on_body` | Each copy of the faces changes the body they are on, as the originals did: copied hole walls make another hole. |
| `not_stated` | The source doesn't say. |

With `steps`, `copies` is `plain` when the source says each copy is the seed's result moved to its
place, and `not_stated` otherwise. A pattern that rebuilds each copy against the model is `unread`.

`layout` is one of the following, or one of the [layouts with arms, stages, points, or a table](#layouts-with-arms-stages-points-or-a-table):

- **`linear`** has one or two `runs`. Each has a `direction` (length 1), a `count`, and a `spacing`.
  Instance k of a run lies k steps along its direction from the original. With two runs,
  `combine: "every_pair"` means every step of the first run together with every step of the
  second, so a 3 by 2 pattern has 6 instances. `symmetric: true` centers a run on the original: its
  count is odd, and instance k lies at (k - (count - 1) / 2) times the pitch. `skipped` lists the
  instances the source leaves out, each by its step along every run, where the original is `[0]` or
  `[0, 0]`.
- **`circular`** has an `axis` (a point and a direction) and a `count` and `spacing` in radians.
  Instance k is the original turned k steps right-handed about the axis direction.
  `orientation` is `turns_with_axis` when the source says each copy turns with the layout.
- **`path`** has the `path` (a whole `sketch`, or some of its `curves`), a `count`, and a `spacing`
  in mm measured along the path's arc length from the original. `path_direction` is `as_listed` when the instances
  go from the first of the `curves` toward the next. With one curve or a whole sketch it's
  `not_stated`: the file doesn't say which way.
  `orientation` is `fixed` when each copy keeps the original's orientation.

`count` always includes the original (`count_includes_original` says so), so a count of 3 makes 2
copies. It has a `parameter` and `factor` like a size when the source binds one. The `spacing` is
in the form the source states:

| `spacing.kind` | Meaning |
|---|---|
| `pitch` | `pitch` is the distance between neighbors. |
| `span` | `span` is the distance from the first instance to the last, so the pitch is `span` / (`count` - 1). |
| `pitch_and_span` | Both are stated. `count` is then 1 + `span` / `pitch`. |
| `gaps` | `gaps` lists the distance from each instance to the next, so `count` is one more than the list. |
| `full_turn` | Circular only: `count` instances evenly around a full turn, 2π / `count` apart. A `span` of a full turn is handed over like this too, because its last instance doesn't repeat the first. |

A `mirror` has a `plane` (`through` a point, with a `normal` of length 1). The original stays, and
the one copy is its reflection. `stitch_tolerance` is there when the source states how closely the
reflection is joined to the original.

#### Layouts with arms, stages, points, or a table

What the layouts above can't say has a `layout.kind` of its own. A reader that doesn't know the kind has to treat
the whole step as `unread`: the copies would be missing or in the wrong place.

**`linear_arms`, `circular_arms`, and `path_arms`** are `linear`, `circular`, and `path` with `arms` in the place of
`count` and `spacing`. In `linear_arms`, each of the `runs` has its own `arms`.

- An arm has an instance at every whole step from `from` to `to`. Step 0 is the original, which always exists.
  Step k lies k times the pitch along the run, so a negative step lies against the direction of the run, or turns
  left-handed about the axis.
- `count` is the number of instances from `from` to `to`, with the original. When the source counts each
  side of a symmetric run on its own, `count_per_side` has that count, which includes the original too.
- With two arms, the first goes along the run and the second against it, each with its own spacing. Both include
  the original, so it's in both counts but exists once.
- A `span` is the distance from the instance at `from` to the one at `to`. One more spacing is `span_per_side`: `span`
  is the distance from the original to the last instance on each side, so the pitch is `span` / `to`. `gaps` start at
  the instance at `from`.
- A symmetric run of an even count has one more instance along the run than against it, so 4 instances go from
  -1 to 2.
- `combine` is `every_pair`, or `one_run_at_a_time`: the second run repeats only the original, so there is no instance
  away from the original along both runs.
- `orientation: "fixed"` on a circle means that each copy is only shifted, not turned. How far it is shifted depends
  on which point of the original goes around the axis, and the file doesn't say which: `carried_point` is
  `not_stated`. Compare with `shape.step`. On a path, a copy can be `fixed`, turn with the tangent of the path
  (`turns_with_path`), or follow its `frenet` frame.

**`stages`** has several layouts in `stages`, applied in order: each stage repeats everything that the stages before it
made, with the original. A stage is one of the layouts with arms, or a `mirror` with a `plane`.

**`points`** makes one copy for each point in `at`, besides the original. A copy is the original shifted so that its
`reference` lands on the point. `reference` is a `point` of the original (`at`), its `centroid`, or `not_stated`.

**`table`** makes one copy per entry of `rows`. Each has the `values` that the sizes in `parameters` take in that copy, in
the same order, and `null` keeps the original's value. Where the copy goes follows from those sizes.

`skipped` names each left-out instance by its step along every run. In `stages`, the steps of all stages follow one
another in one list, and the reflection of a mirror is step 1. In `points`, the copy at the first point is 1, and in
`table` it is the row's `instance`.

`source_options` lists the names of settings that the source keeps with the pattern but that don't change its result.

Suppressed patterns are marked in `suppressed`, as for any step. These stay `unread` with a
reason: scaled and dimension-driven patterns, a radial run, copies that change a seed's sizes along a run, runs
that fill a whole path or go up to a face, copies that are steps of their own, a symmetric run
whose count or distance could be for one side or for both, and settings we don't read.


### Sheet metal

A sheet is built from a base, flanges, and bends. Sizes are dimensions, angles are in radians, and the
sheet's own rule values are plain: `bend_radius` is always an **inside** radius (the face of the bend
that faces the inside of the fold), and `k_factor` is the position of the neutral axis as a fraction of
the thickness, counted from the inside face. `null` for either says that the design states none; the
sheet's rule, from its base, then applies. A step with a size, a profile plane, or an edge we can't find on
the stored shape is `unread`, and so is one that has sheet-metal options we don't read.

- **`sheet_base`** is a closed `profile` given a `thickness`. `normal` is the normal of the profile's
  sketch, and `side` says where the thickness lies against it: `along_normal`, `against_normal`, or
  `symmetric` (half on each side). The base's `bend_radius` and `k_factor` are the rule's values for the
  bends that follow.
- **`sheet_edge_flange`** grows a wall from `edges` of the sheet, all of them from the stored shape just
  before the step, along their whole length. An edge is `described` instead when the file gives a
  straight edge by its two ends and stores no shape to find it on: find the whole edge of your body
  that runs between them. `angle` is the angle the wall turns through from the plane of
  the face the edge bounds, so a right-angled flange is π/2. `height` counts from `height_from`:
  `outer_sharp` is the line where the outer faces of the base and the wall would meet if the bend were
  sharp, and `inner_sharp` the same for the inner faces. `bend_position` says where the bend lies:
  `material_inside` starts it inside the outer edges, measured from the reference plane through the base's
  other edge, `material_outside` puts the reference plane through the picked edge with the material outside
  it, and `at_edge` starts the bend at the picked edge. `thickness` is `null` when the flange has the sheet's own.
- **`sheet_attached_plate`** is a flat plate: a closed `profile` with a `thickness` and a `side`, as in
  `sheet_base`. Its `edges` are the sheet edges it is to be joined to. It does not touch them until the
  bend that names it.
- **`sheet_bend`** joins the step `plate` to `edges` of the sheet with an `inside_radius`. `relief` and
  `transition` are `null` when the design states none. A relief has the source's own `form` (for example
  `style_default`, the relief the source's style gives) with its `width`, `depth`, `minimum_remnant` (the
  least material left beside it), and `seam_gap` (the gap between adjacent sheet edges). A transition has a
  `form` and a `radius`. We describe the sizes the design states; the shape a named `form` makes is the
  source's own.

- **`sheet_contour_flange`** is a sheet from an open `profile` of `curves`, with a bend of `bend_radius` at
  each corner of the chain. It is extruded along `direction` with `first`, `second`, and `symmetric` as in an
  [extrude](#extrude-and-revolve), and thickened by `thickness` to one `side` of the profile. `left` and `right`
  are seen with the sketch's `normal` pointing at you, while you walk the chain: along the first curve from its
  start to its end (an arc from `from` to `to`), and on through the others as listed (`"walk": "as_listed"`). When
  the first curve doesn't end where the second one is, we don't know which way the walk goes: `not_stated`. Whether the
  result joins a sheet that is already there isn't stated either.
- **`sheet_corner`** is a corner that the source keeps as a step after the step `bend`. `changes_shape` is always
  `false`: the shape after it is the same as before, so you can skip it.
- **`sheet_hem`** folds the sheet back over itself at `edges`. `over` is the face it folds over: the
  `face_of_picked_edge`, or the `opposite_face` of the sheet. `fold_position` is `at_edge` when the fold starts
  at the picked edge, and `tangent_to_side` when the fold is tangent to the plane of the sheet's end face.
  Both can be `not_stated`. `rule_bend_radius` is the bend radius of the sheet's rule, when the source keeps it
  with the hem. The hem doesn't fold with it: `form` says how it folds.

| `form.kind` | Meaning |
|---|---|
| `flat`, `open` | Folds through half a turn and runs back parallel to the face at `gap`, so the inside radius of the fold is half the gap. A `flat` hem can have a `gap` of `null`: the file states none. |
| `flat_or_open` | The same, but the file doesn't say which of the two it is. |
| `teardrop` | Folds past half a turn with `inside_radius`, then runs straight back until its inner face is `gap` from the face. |
| `rolled` | An arc of `inside_radius` through `angle`, with no straight part. |

A hem's `length` counts from what `length_from` says: `outer_apex` is the outermost point of the fold, measured
along the face to the free end, `developed` is the length of flat sheet the hem takes, and `not_stated` means that
the file doesn't say.

#### Sheet rules

`sheet_rules` lists the rules of the design: sizes that several steps share. The list is left out when there are
none. `sheet_base`, `sheet_edge_flange`, `sheet_contour_flange`, and `sheet_hem` have the id of their rule in `rule`
when the design names one.

**The step's own values win.** Build with the step's value, and use the rule for what the step leaves `null`. A base
flange, edge flange, or contour flange that states another value than its rule is `unread` for now.

| Field | Meaning |
|---|---|
| `id`, `name` | The rule's id, and its name when it has one. |
| `thickness` | The thickness of the sheet, or `null`. In a rule, `null` means that the file states nothing or that we can't read it. |
| `bend_radius`, `bend_radius_side` | The radius of a bend, or `null`, and whether it is the `inside` or the `outside` radius of the bend. With `not_stated`, the file gives a radius but not which one. |
| `bend_allowance` | How the flat length of a bend is found: by a `k_factor`, by a table or formula we can't describe yet (`not_described`), or `not_stated`. |
| `k_factor` | The K-factor, counted as above, or `null`. |
| `relief` | The cut beside a bend, or `null`: its `shape` (`obround` is a slot with round ends), `width`, `width_in_thicknesses` (the width as a multiple of the thickness), and `depth`. |
| `source_options` | The names of settings of the rule that we don't read. |

A corner break that rounds or chamfers the edges across a sheet's thickness is a `fillet` or a `chamfer`.

These stay `unread`: walls mitered at their corners, bends of a sheet along a line, seams, corners that change the shape, unfolds, refolds, and flat patterns. The
design layer has no readable unfold or refold yet. So are hems whose form the file names only in its own words, and
contour flanges that are attached to an edge, thickened to both sides, or bent with other radii at some corners.

### Walls and changing radii

A wall about a profile and a radius that changes along an edge are not new fields on `extrude`,
`revolve`, and `fillet`. A reader written for the plain step would skip the field it doesn't know
and build a solid, or round every edge with one radius. So each has a `kind` of its own, and such
a reader takes it as `unread`. A step that has neither is written exactly as before.

**`thin_extrude` and `thin_revolve`** have every field of `extrude` and `revolve`, with the same
meaning, and one more, `wall`. The `profile` is usually `curves`, and the wall is built about them
instead of filling them. A module that doesn't know walls must not use these steps as a solid.

| `wall` field | Meaning |
|---|---|
| `thickness` | One of the three forms below. |
| `ends` | Where the profile is open: `{"kind": "capped", "thickness": …}` closes each end with that thickness, `{"kind": "merged"}` merges them. `null` when the source doesn't say. |
| `corners` | `{"kind": "sharp"}`, `{"kind": "round", "radius": …}`, or `null` when the source doesn't say. |

| `thickness.kind` | Meaning |
|---|---|
| `one_side` | The whole `thickness` lies on one `side` of the profile. `inside` is into the material a closed profile bounds, and `outside` is away from it. `left` and `right` are for one open curve and are seen with the profile sketch's normal pointing at you. The design doesn't say which way along the curve you walk, so the side has `"walk": "not_stated"`: don't guess it. |
| `both_sides` | The `total` thickness is split equally: half on each side of the profile. |
| `two_sides` | A thickness on each side: `outside` and `inside`, with the same meaning as above. |

A wall that is thicker on one side of its start than on the other, and a left or right wall about
more than one curve, make the step `unread`.

**`variable_fillet`** has the `sets` of a `fillet`. A set whose radius changes has this `size`,
and any other set keeps its usual `size`:

```json
{"kind": "variable", "between": "linear", "start": {"kind": "first_edge_start"},
 "stations": [{"at": {"along": "chain", "fraction": 0}, "radius": {"value": 2, "unit": "mm"}},
              {"at": {"along": "chain", "fraction": 1}, "radius": {"value": 5, "unit": "mm"}}]}
```

- Each station has a `radius` (not a diameter) and a place, `at`. With `"along": "chain"`,
  `fraction` is a position on the whole chain of the set's edges, 0 at its start and 1 at its end.
  With `"along": "edge"`, the station names that one `edge` (as in `edges`), and `fraction` is a
  position on it, 0 at the edge's `start` and 1 at its `end`, as that edge is handed over.
  The file doesn't say whether a fraction counts by length or by the curve's own parameter. On
  lines and arcs the two are the same.
- `start` says where the chain begins. `first_edge_start` is the `start` of the first edge of the
  set, as that edge is handed over. When the file's own edge runs the other way, `start` is the
  vertex instead. `{"kind": "vertex", "at": [x, y, z]}` is the vertex the source
  names, which comes from the stored shape.
- `between` is how the radius runs from one station to the next: `linear` (a straight blend between
  stations) or `smooth` (one smooth surface through all of them). It is `not_stated` when the
  source doesn't say.

A station at a constructed point, a station outside 0 to 1, a start vertex that we can't place,
and a set whose edges the source extends along tangent edges (so the chain isn't listed) make the
step `unread`.

### Draft

A `draft` tilts `faces` about a flat neutral face, `neutral`, which stays where it is.

- `pull` is the direction of the draft, a unit vector.
- `angle` is signed, in radians, and is the tilt of the faces from `pull`. A positive angle removes
  material on the side of the neutral plane that `pull` points to: a boss narrows toward `pull`, and
  a pocket widens toward it. A negative angle adds material there. `pull` is along the neutral
  face's outward normal, or against it.
- `neutral.faces` has one face, with its plane and a point on it.

A draft with several sets, two angles or a symmetric one, a varying angle, a pull of its own, a
parting line, fixed edges, or a neutral element that isn't one flat face of the shape before the
step is `unread`.

### Loft, sweep, and coil

All four have `solid` (`true` for a solid, `false` for a surface; a coil has it only when the
source states it) and an `effect`, as an extrude has. A step the source states more about than is
described here is `unread`, with the reason. `source_options` lists the names of the source's own
options and settings that we kept without reading them.

A **path** is one of:

- `{"kind": "curves", "sketch", "curves", "path_direction"}`: curves of a sketch in `sketches`, in
  path order.
- `{"kind": "curves_3d", "sketch", "curves", "path_direction"}`: the same for a 3D sketch. Look
  `sketch` up in `sketches_3d`, not in `sketches`.
- `{"kind": "curves_of_sketches", "curves", "path_direction"}`: curves of several flat sketches, in
  path order. Each entry of `curves` has its `sketch` and its `curve`. Only the path of a sweep has this form.
- `{"kind": "edges", "edges", "path_direction"}`: picked edges of the stored shape, each with how
  well it is known, in path order.
- `{"kind": "shapes", "shapes", "path_direction"}`: edges that an earlier step made as curves, in path
  order. Each entry of `shapes` is the edge itself in the model: a `line`, an `arc`, or a `circle`, with
  the fields of a curve of a [3D sketch](#3d-sketches) and no `id`. Only the path of a sweep has this form.

`path_direction` is `as_listed` when the path runs from the first of its curves or edges toward
the next, which is the order the source states. A path of one curve or one edge is
`not_stated`: the file doesn't say which way a single curve runs, so we don't say it runs from its
start to its end. A curve of a longer path can be drawn against the path, so compare the ends of
neighbors.

**A whole sketch as a path** names no curves, so the source states no order. We work it out from the
ends of the curves, and `curves` has the result:

- `order: "from_ends"` says so. It's there when there are several curves. `path_direction` is then
  `not_stated`: read the list from the front or from the back, both are the same path.
- `path_start: "not_stated"` is there when the chain is closed. The source doesn't say where on it the path
  starts, and the first of `curves` is only where our list begins.
- Helper curves (`construction` is `true`) and points are not part of the path.

This needs one chain in which each end meets exactly one other end, within 0.0001 mm, except the two
loose ends of an open chain. The step is `unread`, with its own reason, when more than two ends meet at a
point, a curve ends in the middle of another, a curve is closed and stands beside others, two curves lie
on each other, or there is a gap. It is also `unread` when a curve has no known shape or ends, when the file
doesn't say whether a curve is a helper, and with more than 256 curves. Curves that only cross between
their ends keep their place in the chain, because their ends still give one order.

A path in a 3D sketch is `unread` as a whole when one of its curves is.

**`loft`** passes through its `sections` in the order the source states: a point section at the
start first, then the profiles, then a point section at the end.

- A section is `{"kind": "profile", "profile"}` (a [profile](#profiles)), `{"kind": "face",
  "faces"}` (picked faces: the section is the face itself), or `{"kind": "point", "at"}`. A point
  can only be the first or the last section.
- `closed` is `true` when the loft joins its last section to its first. `ruled` is `true` when the
  surface between neighboring sections is ruled. `max_degree` is the source's limit for the degree
  of the surface. `merge_tangent_faces` is `true` when faces of the result that meet tangentially
  become one face. Each is `null` when the source doesn't state it.
- `start_alignment` is always `not_stated`: how the start points of the sections line up is not
  in the file, and a loft that states a seam or a correspondence is `unread`.
- `guides` lists the curves the surface follows besides its sections, each as `{"path"}`.
- A loft with an end condition on a section or a point, a centerline, a section put at a frame
  away from its sketch, sections in a second direction, a seam, a flipped section, a stated
  correspondence, or shape controls other than the three above is `unread`.

**`sweep`** moves its `section` (a profile) along `path`.

- `path_extent` is `null` when the source states none. Otherwise `along_fraction` and
  `against_fraction` are the fractions of the path the sweep covers from the section in the way
  the path runs and against it. Each is `null` when not stated.
- `orientation.kind` is `minimum_twist` (a law the source documents as twist-minimizing), `frenet` (it
  follows the Frenet frame of the path), `follow_path` (it keeps its angle to the path's tangent),
  `fixed` (it keeps its orientation), or `not_stated`.
- `twist` is the total twist over the whole path, in radians, positive right-handed about the way
  the path runs, as the design's rules state it. `end_scale` is the factor the section has at the end of the path: it is 1 at the
  start and changes linearly between. Each is `null` when not stated.
- `transition` is how the sweep passes a sharp corner of its path: `carried` (the section crosses
  the corner without turning and nothing joins the pieces), `mitre` (the pieces swept along the two
  sides extend until they meet), `round` (the section turns about the corner and a rounded piece
  joins them), or `null`.
- `guide` is only there when the source has a guide rail: its `path` and `path_extent`, which
  read like the path's.
- A twist other than zero, an end scale other than 1, or a part of a path or guide needs a path
  whose `path_direction` is `as_listed`. Without that, as with a whole sketch, the step is `unread`. So is a sweep that tapers the section (the source states the angle but
  not which way it narrows), that holds an axis of the section along a direction, that is
  oriented by a curve or by faces, that passes the corner with an open gap, or whose section is
  given by size instead of a profile.

**`coil`** winds a section given by size round a helix.

- `axis.through` is a point on the axis, and `axis.direction` is the way the coil advances along
  it. The helix starts in the plane through `through` normal to `direction`.
- `start_direction` is the unit vector from the axis toward the start of the helix. `diameter` is
  the diameter of the helix there.
- `pitch` is the advance along the axis per turn, `height` the whole advance, and `turns` the
  number of turns, without a unit. The source states two of them, named in `stated`, and the third
  follows: `height` = `pitch` × `turns`.
- With `r` = `diameter` / 2 and `t` from 0 to 2π × `turns`, a right-handed coil passes through
  `through` + `r` (cos `t` · `start_direction` + sin `t` · (`direction` × `start_direction`)) +
  `pitch` · `t` / 2π · `direction`. A left-handed coil is the same with the sine term negated.
  `hand` says which one it is.
- `section` is `{"kind": "circle", "diameter"}` or `{"kind": "triangle", "altitude", "apex"}`.
  `section_plane` says how it lies: `through_axis` for a triangle, which lies in the plane of the
  axis and the start of the helix with one side parallel to the axis. `apex` says whether the
  opposite vertex points `outward`, away from the axis, or `inward`, toward it. For a circle
  `section_plane` is `not_stated`: the file doesn't say which plane a circle lies in.
- `section_placement` is `inside`, `center`, or `outside`: where the section lies relative to the
  helix, toward the axis, on the helix, or away from it. For a triangle, `center` puts the middle
  of its altitude on the helix.
- A coil that widens or narrows, a flat spiral, a coil that starts at a point or on a circle, a
  hollow section, a square section, a triangle whose apex isn't stated, and a triangle that lies
  `inside` or `outside` the helix (the file doesn't say which point of it lies on the helix) are
  `unread`.

**`helical_sweep`** sweeps a sketch `profile` (every closed boundary of the sketch) along a
helix. `axis`, `pitch`, `height`, `turns`, `stated`, and `hand` read like a coil's. The helix
starts where the profile lies, so its radius is the distance of the profile from the axis, and it
advances from there along `axis.direction`. A helix that widens or narrows is `unread`.

A sweep's `section` is a `profile`, or `{"kind": "circle", "diameter": …}`: a circle of that diameter, which
the source gives by its size with no sketch. `center` is `not_stated`: we don't know where the circle's
center lies or how its plane stands to the path. A coil of a tube has the section `{"kind": "hollow_circle",
"diameter": …, "inner_diameter": …}`, both across the wall that `circle` would fill. A thin-walled loft, and
a loft or sweep whose file states neither a solid nor a surface, are `unread`.

## Picked edges and faces

| `known` | Meaning | What you get |
|---|---|---|
| `stored` | We found it on the shape the file stores from just before this step. | Its geometry as it was there. |
| `described` | The file stores no such shape, or the edge isn't on it, but the pick says something about itself. | The `edge` fields the pick has, or for a face what it `lies_on`, and a `reason`. |
| `no` | We don't know which one it is. | A `reason`. |

**An edge** has its `curve` with the range it covers (`from` and `to`), the `start` point at `from`
and the `end` point at `to`, a `middle` point on the edge between them, the `direction` from start
to end at that point, and the `faces` beside it. A `described` edge has only some of these. When
all we know of it is the line it lies on, its curve is an `infinite_line`.

**A face** has its `surface`, its `body`, and a `point` on it. `point_on` is `inside` when the point
is inside the face, and `border` when it's on one of its edges. We find an inside point for flat
faces only.

A `described` face has no `surface`. It has the surface it `lies_on`, a `point` on it, or both. We don't know which
side of that surface the body is on: a plane's `normal` can point either way there, and `material` is left out.

For a `stored` face:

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

### 3D sketches

A 3D sketch has no plane, so it is never in `sketches`, and its step is `sketch_3d`, not `sketch`.
Look its `sketch` id up in `sketches_3d`. That list is left out when the design has no 3D sketch, so
a missing `sketches_3d` means there are none. A sweep's path and the guide of a sweep or a loft can run along a
3D sketch: see `curves_3d` under [Loft, sweep, and coil](#loft-sweep-and-coil). Anything that uses a 3D sketch as
a profile, a tool, or the path of a pattern stays `unread` for now, and so does a 3D sketch whose curves or
constraints we can't read at all. Its reason says why.

Each entry has `id`, `name`, `step`, `curves`, and `constraints`. A curve has its `id` and `construction`,
which is `true`, `false`, or `null` when the file doesn't state it, as in a flat sketch. Points are `[x, y, z]`
in mm. Every curve is one of:

| `kind` | Fields |
|---|---|
| `point` | `at`. |
| `line` | `start` and `end`. |
| `circle` | `center`, `axis` (length 1), `radius`, and `x_axis` when the file states where the circle starts. |
| `arc` | `center`, `axis`, `x_axis`, `radius`, `from`, and `to`. They mean what they do for a flat arc, counterclockwise from `x_axis` around `axis`, in radians, with `from` below `to`. |
| `spline` | As in a flat sketch, with three numbers in each pole. `from` and `to` are the values in `knots`. |
| `unread` | A form we can't describe, with its `source_kind` and a `reason`. The other curves of the sketch stay. |

A `roles` list on a curve says it is the `start`, `end`, or `center` of another curve (`curve`, `as`).
`derived: "include"` says the curve was included from other geometry. Its own shape is what we hand over,
not where it came from.

`constraints` has every constraint and dimension of the sketch, and one we can't describe is `unread` with
a `source_kind`. `on` lists the curves it acts on. A `length` is the length of one line and a `distance` the
distance between two points, each with its `value` (a size) and `drives`. `parallel_to_direction` has a
`direction` of length 1. `coincident`, `parallel`, `perpendicular`, `collinear`, and `tangent` have two curves. One
the file doesn't give both curves of is `unread`.
`active: false` marks a constraint that is switched off.

`notes` doesn't say that construction is unstated, because `null` says it.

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

## Bodies and `shape.step`

Each entry of `bodies` has `shape_items`, which says which items of `shape.step` are that body. The
STEP writer makes one `MANIFOLD_SOLID_BREP`, `BREP_WITH_VOIDS`, or `SHELL_BASED_SURFACE_MODEL` for
each region of a body and names it after the body, so we match by name. We never match by order
alone.

```json
{"id": "…", "kind": "solid", "name": "Lid",
 "shape_items": {"state": "found", "items": [{"entity": "#176", "type": "MANIFOLD_SOLID_BREP"}]}}
```

| `shape_items.state` | Meaning |
|---|---|
| `found` | `items` has each item of the file that is this body, in file order. `entity` is its number in the file, such as `#176`, and `type` is its STEP type. More than one item means the writer split the body. A body that the source moved is placed by the file's own mapping, and the item is still this one. |
| `left_out` | The writer made no solid or surface model for this body, so it isn't in the file. |
| `not_stated` | We can't show which item it is. `reason` says why. |

A body is `found` when:

- it is the only body, and then every solid or surface model of the file is its, or
- there are several bodies and its name is not empty, is plain ASCII, and no other body has it,
  and the file has an item with that name.

`left_out` needs the same, and then a file with no such item and no unnamed item that could stand
in for one. `not_stated` covers a body without a name, a name that another body has too, a
name with characters other than printable ASCII, a wire or mixed body (the writer also makes
unnamed items for those), and a body that could be one of the unnamed items of the file, such as a
surface written as a geometric set. It is also `not_stated` when there is no `shape.step`.

`items` lists solids and surface models only. Wire and point items are never in it.

## Color, material, and visibility

An entry of `bodies` also says how the body looks and what it is made of, when the file states it:

```json
{"id": "…", "kind": "solid", "name": "Lid",
 "color": {"rgb": [0.8, 0.1, 0.1], "opacity": 1.0},
 "face_colors": [
   {"face": {"id": "…", "body": "…", "surface": {"kind": "plane", "origin": [0, 0, 5], "normal": [0, 0, 1]},
             "point": [12.5, 4.0, 5.0], "point_on": "inside"},
    "color": {"rgb": [1.0, 1.0, 1.0], "opacity": 1.0}}],
 "material": {"name": "Steel", "density": 7.85},
 "visible": true}
```

| Field | Meaning |
|---|---|
| `color` | The body's color. `rgb` is sRGB from 0 to 1, and `opacity` is 1 for a solid color and 0 for an invisible one. |
| `face_colors` | The faces whose color differs from the body's. `face` has the same fields as a picked face, so find it in `shape.step` by its surface and its point. |
| `material` | The material's `name`, and its `density` in g/cm3. Either can be missing. |
| `visible` | Whether the source shows the body. |

- A field that is missing means the file doesn't state it. Don't fill in a default as if it did.
- The colors are the ones the SolidCraft writer uses. An appearance wins over a color stored with the
  body, and when every face has the same color, it is the body's.
- A `point_on` of `border` is on an edge of the face. We give it only when the faces beside it have
  another kind of surface or another radius, so the surface tells them apart.
- A color or a material we can't tie to a body or a face is in `notes`: one for a single placed
  instance, one for an earlier shape, or one for a face we can't point to. Two different colors or
  materials for the same body are left out with a note too.
- Textures, roughness, and other surface properties are not handed over. A note says so. Mass and
  friction are not handed over either.
- In an [assembly](module-assembly.md), a part cut out of the assembly's file has these fields too.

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

These stay in the list as `unread`:

- the lofts, sweeps, and coils named under [Loft, sweep, and coil](#loft-sweep-and-coil)
- the drafts, walls, and changing radii named under [Walls and changing radii](#walls-and-changing-radii) and [Draft](#draft)
- the sheet-metal steps named under [Sheet rules](#sheet-rules), such as unfolds and refolds
- tapered holes, holes drilled to both sides of their sketch, and holes that start on a plane apart from it
- splits that keep only some pieces, use up their tool, or extend a sketch
- ellipses and other curves in a 3D sketch that the design layer doesn't read yet, and 3D sketches that
  are profiles, tools, or paths of patterns
- paths along a whole sketch whose curves don't form one chain, and paths along a curve we can't describe
- scales of bodies, and the face steps named under [Steps on faces](#steps-on-faces)
- the patterns named under [Pattern and mirror](#pattern-and-mirror)

[What a module gets for an assembly](module-assembly.md), with its joints, is on its own page.

## Questions for module authors

1. For a chamfer with two different sizes: which face does your program measure the first one on?
2. Which of the missing steps should come first?
