# SketchUp

Dutchman can convert SketchUp models (`.skp`) into SolidCraft designs. The reader is new and is
left out of release builds for now: they recognize a SketchUp file and say that they can't read
it yet. Until then, export a STEP file from SketchUp, if your version offers it, and convert that.
A build made with the `import-skp` feature reads SketchUp files as this page describes
(see [Building it yourself](#building-it-yourself)).

Compare the result with the original before you rely on it.

## What comes over

| In SketchUp | In the SolidCraft design |
|---|---|
| Groups and components | Placed components, nested as in the model. A component placed many times is written once and placed many times. |
| A component placed at another size | A component of its own for each size. |
| A component placed in more than one color | A component of its own for each color, when it has unpainted faces that take the color of their placement. |
| A closed group or component | A solid. A sealed space inside it stays a hollow. |
| A group or component with gaps | A surface. See [Why a body stays a surface](#why-a-body-stays-a-surface). |
| One shape stored as many groups, each with a face or a few | One body, when the faces of the groups meet along the same edges. See [Pieces and rooms](#pieces-and-rooms). |
| A body with walls inside, such as a house | One solid for each room. See [Pieces and rooms](#pieces-and-rooms). |
| Flat faces | Flat faces. |
| Round holes, rods, and rounded edges drawn with SketchUp's arcs and circles | True cylinders, so a hole can be picked and has a radius. |
| Countersinks, chamfered rims, and tapered pins drawn the same way | True cones. |
| Balls, domes, and rings | True spheres and rings (tori), where SketchUp's own arcs state the shape both around the axis and across it. |
| Other curved shapes, such as terrain | The flat faces SketchUp draws them with. |
| Lines drawn without faces | Sketches. See [Drawn lines](#drawn-lines). |
| Colors | Colors. A textured material keeps only its color. |
| Hidden groups, components, and bodies | Hidden. |

A true round surface has a slightly different volume from SketchUp's, which counts the flat strips.

## What does not come over

- **The steps you drew.** A SketchUp file holds shapes, not steps. With the Full preset, simple parts
  get sketches and extrusions that are worked out from the shape. Other solids have no features to
  edit, but you can add features to them in SolidCraft.
- **Tags** (called layers in older versions). SolidCraft designs have none. What a tag hides
  stays hidden.
- **Textures and pictures.**
- **Texts, dimensions, guides, and section planes.** Add those you need again in SolidCraft.
- **Scenes**, with their cameras and what only they hide. The design shows what the model itself
  shows.
- **Drawn lines with many bends out of their plane**, or that are too short to draw.
- **Components and groups that hold no faces and no lines**, only things such as guides or texts.
  One that also holds a component with faces or lines is kept. When some faces of an older file
  could not be read, all are kept, as an empty one may be missing its faces.
- **Components that are in the file but placed nowhere** in the model.
- **Single hidden faces.** A body can only be hidden as a whole, so a hidden face of a body that
  otherwise shows is shown.
- **The names of pieces that were joined.** The body has the name of the group around them.

The report names what your file has of these. The codes are listed in
[JSON reports](json.md#loss-code-vocabulary).

## Drawn lines

Lines, arcs, and circles that no face uses become sketches of the component they are drawn in, one
sketch for each plane and tag. A drawing without any faces converts too, such as outlines for a
laser cutter.

- Next to bodies, a sketch starts hidden. Turn it on in SolidCraft's browser to see it.
- A line that leaves its plane is split into flat parts, each in the sketch of its plane. One that
  would take more than 12 parts, such as a coil, is left out, and the report counts it. Draw it
  again in SolidCraft, or split it in SketchUp into shorter lines.
- Lines that SketchUp hides get sketches of their own, with "hidden" in the name. They may show, as
  a sketch can't be marked hidden. Hide or delete those you don't need.

Edges of faces are part of their body and get no sketch.

## Pieces and rooms

Some programs write one solid into a SketchUp file as hundreds of groups with a face or a few each.
Dutchman joins such pieces into one body where their faces meet along the same edges. It joins only
groups that sit directly in the same group, have the same tag, are all shown or all hidden, and are
each placed once. It adds no face and closes no gap, so a body with a hole stays a surface.

When a body has walls inside, such as a house with rooms, each room becomes a solid with its own
copy of the walls around it. Solids that touch only along an edge come apart too. A wall that ends
inside a room divides nothing and becomes a surface of its own. Of two faces that lie exactly on
each other, one stays. Where it isn't certain how to divide a body, it stays as it is. To get one
solid from several rooms, combine them in SolidCraft, or delete the walls inside in SketchUp before
you convert.

## Look before you convert

`dutchman inspect` reads the file and writes nothing. It says how many parts and placements there
are, how many bodies are closed and open, how many lines are drawn without faces, which SketchUp
version saved the file, and which unit it shows lengths in (files from before SketchUp 2021 don't
say). Then come the same notes as after a conversion.

```sh
dutchman inspect house.skp
```

```text
SketchUp model (.skp, .skb): 3 parts, 7 placements
bodies: 4 closed (solids), 1 open (surfaces)
drawn lines without faces: 2
saved by: SketchUp 21.0.1
lengths shown in: millimeter
```

## Why a body stays a surface

SketchUp lets faces end anywhere. A body is a solid only when its faces close around a space with
no gap, and when each edge joins exactly two faces. Dutchman never fills a gap by guessing, so a
body that doesn't close stays a surface with the faces you drew. The report says how many there
are, why, and where to look in the first one, as a part name and a position in millimeters.

| The report says | What to look for in SketchUp |
|---|---|
| an edge that has only one face, such as at a gap | A missing face, or a small gap between two edges that should meet. |
| an edge shared by three or more faces, such as at a wall inside | A face inside the body, or two bodies that touch in one group, that could not be divided with certainty. |
| a face that runs along one of its edges twice | An edge that ends in the middle of a face. |
| a flat shell that encloses no space | Faces that lie on each other, or a sheet with no thickness. |
| a surface that has only one side | A twisted strip of faces. |
| a face too thin to have a plane, or an edge too short | A sliver left over from an intersection. |
| a face whose corners do not lie in one plane | A face that was bent. Draw a line between two of its corners to split it. |

### Repair it in SketchUp

1. Select the group or component and open **Entity Info**. A closed one shows a volume. One that
   isn't closed shows none.
2. Open the group for editing, and turn on **Hidden Geometry** in the **View** menu.
3. Go to the place the report names. The position counts from the part's own axes.
4. For a gap, trace one edge along the hole with the **Line** tool, and SketchUp fills the
   face. For a wall inside, select that face and delete it. Delete loose edges you don't need:
   they don't open a body, but they come over as sketches.
5. When two bodies touch, make each a group of its own.
6. Close the group and look at **Entity Info** again. When it shows a volume, save the file and
   convert it again.

It also helps to make each part a group or component before you start: faces drawn loose in the
model stick to each other and are read as one part.

## Units

Sizes stay as they are in the model. SketchUp shows lengths in the unit chosen under
**Window > Model Info > Units**, but that choice doesn't change the shape, and it doesn't change
the result. Positions in the report are always in millimeters.

If a design is too large or too small by a factor such as 25.4 or 1,000, it has that size in
SketchUp too. Measure an edge there, scale the model, save, and convert it again.

## Tags

A SolidCraft design has no tags, so they are left out, and the report says how many there were.
A group or component that a tag hides is hidden in the design. When a body has faces with several
tags, it is hidden only when all its faces are, and the report counts those faces. When the file
does not name a tag, what has that tag shows, and the report counts that too.

If you use tags to tell parts apart, name the groups and components as well: those names come
over. A sketch of drawn lines has their tag in its name.

## Backups

SketchUp keeps the save before the last one as a backup with the ending `.skb`. It has the same
format, so you can convert it like a `.skp`, for example when the model itself is damaged. In a
folder, a backup is skipped when its `.skp` is beside it.

A SketchUp file with another ending, or none, is recognized by its first bytes when you name it or
drop it into the app.

## Older files

Files from many versions of SketchUp can be read. Reading a file over 20 MB from before
SketchUp 2021 can take several minutes, and the report says so. When some of an older file's faces
could not be reached, the report gives the number and the result counts as partial. If you have a
newer SketchUp, open the file there, save it in a current format, and convert that copy.

## If it doesn't convert

| Dutchman says | What to do |
|---|---|
| The file could not be read | Open it in SketchUp, save it again, and convert the new copy. |
| Part of the design would be missing | Save it from a newer SketchUp and convert that copy. |
| The file has no faces or lines to convert | It is empty, or holds only things such as guides or components placed nowhere. Draw faces or lines, or place the components in the model. |
| None of its lines can be drawn in a sketch | The file has lines and no faces, and no line lies in one plane. Make faces from the lines, or draw them flat. |
| Its edges have no length or no usable end | Draw them again in SketchUp. |
| The file is not converted | The details say why. If it is very large, save parts of it as files of their own and convert those. |

If it still doesn't convert, see [Troubleshooting](troubleshooting.md).

## Building it yourself

```sh
cargo build --release -p dutchman --features import-skp
```

`dutchman formats` then lists SketchUp files as converted.
