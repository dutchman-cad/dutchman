# FreeCAD documents (`.FCStd`)

FreeCAD documents convert through cadmpeg's `fcstd` codec. Checked in SolidCraft, all 19
of the test documents (pads, pockets, revolves, holes, fillets, chamfers, shells, and a
three-part assembly) come out at FreeCAD's volume. Before 0.1.5 FreeCAD documents converted
in the nightly builds only: cadmpeg 0.6.3 stored some faces as replicas of curves, kept each
feature's intermediate shape as a body of its own and could turn revolved faces inwards.

Faces with internal or external edge uses retain those edges as shell wire geometry.
Their actual boundary edges still determine shell closure; native face associations that
cannot be carried are reported.

When a feature blocks SolidCraft history conversion, earlier editable features and resolved
sketches are kept live in the part's own timeline, followed by a **Remove** feature that takes away the bodies they make and one **Import** named "Rest of the design" that holds the source's final shape. The visible result is exactly the original shape, with one body per source body. Roll the timeline marker back before **Remove** to see and edit the body the converted features build; to keep modeling from them, delete or suppress the last two features. SolidCraft needs the CLI to name the bodies the features make; without it the kept features stay in a hidden **Editable history (partial)** component beside the visible Import, as before. The report names the blocker and counts retained source features;
`mode: partial_history` and verification `partial` distinguish this from full verified
history. The reason says whether retained features replayed or remain unverified. Later
sketches with unresolved planes are reported and left out. A sketch
that fails replay is retried without constraints, with the loss reported. If there is
no body-building prefix, resolved sketches remain hidden beside the imported shape for
reference. A measured shape mismatch removes unconfirmed body-building features from the
written design. The imported final shape remains visible, and the report names
the failed check and its measured difference. Earlier source imports and independent
sketches remain available; a successfully replayed body cannot stay merely because
its features run without errors. SolidCraft's numerical eval includes hidden bodies
as well as the visible final shape.

## Incomplete inputs

A `.FCStd` document needs a readable ZIP container and a `Document.xml` member.
If either cannot be read, the message names it and asks you to open the original
in FreeCAD and save a new `.FCStd` copy.

## What converts

The pinned reader lists child occurrences on their product definitions. Dutchman
walks that structure for component catalogs and linked-part selection, including
shared definitions inserted more than once. The document root remains separate
from its placed parts. Hidden-body filtering checks each insertion: a shown
instance keeps shared geometry even when another instance is under a hidden
container.

- **Geometry**, written as a SolidCraft import and checked in SolidCraft like any other.
  Only the bodies FreeCAD shows convert: a body cadmpeg marks hidden (`visible: false`, as it
  marks the shape of each step inside a PartDesign Body) is left out, with the geometry only
  it uses, and the report says how many were (`Info`). A curve or surface the shown bodies use
  keeps its construction, such as the full ellipse a trimmed elliptical edge is cut from, even
  when that construction is stored with a hidden step. A document that hides every body
  converts all of them, as stored.
- **Components**, when cadmpeg says which bodies each owns, as for a Fusion design.
  External `App::Link` references to Bodies and Parts in other `.FCStd` documents convert
  as geometry in component occurrences at their stored placements, including assemblies with
  no geometry in the assembly document itself. Link arrays place each element once.
  Dutchman looks for the referenced file beside the assembly first, then uses the shared
  [project and search folders](inventor.md#finding-the-part-files) (`--project`, `--search`).
  A missing or unreadable linked file is left out and reported by name; the other components
  still convert. Cyclic links are left out and reported, with nesting limited to 32 levels.
  Links that name only a document identifier, or select subelements, are not supported yet.
  A PartDesign Body that an Assembly container links from its own document converts once, in
  the link's component at the link's placement, with its own history (sketches, pads, pockets,
  revolutions) mapped and checked like a standalone Body's. The document's original Body,
  which a visible, unsuppressed Assembly link places (also through a link to a link), is not
  placed again; a Body no such link places, or that a Part container places, stays placed as
  stored. The report says how many original Bodies were folded into their links. When a
  feature of a Body cannot be told from another Body's (a Boolean or a sketch used by two
  Bodies), the report names it as a warning and that Body stays as stored, without its
  history. Sketches and datums no feature uses are named in the report too.
- **Assembly joints and grounding** of FreeCAD's own Assembly workbench. A grounded part is
  held fixed to the design where it is stored, as a rigid joint to the design. Every joint is
  written where the file places its parts, so converting moves nothing. See
  [Assembly workbench joints](#assembly-workbench-joints).
- **Assembly3 and Assembly4 files** can keep their component tree: each part is one component,
  used wherever the file places it, with its nesting, name, and position. We have no file saved
  by either add-on: this support is tested on documents we made ourselves. An Assembly3 assembly
  is recognized when it lists only its lists of parts, constraints, and elements, at least two of
  them. It becomes a component that holds its parts, and its own list of visible parts decides
  which are hidden. A hidden original that a link places isn't placed a second time. Folders and
  settings objects hold no shape, so they aren't written as components. A linked file that isn't
  there is named, as above. A member with a shape that isn't put into its assembly, such as a
  sketch, is named and stays where it is stored.
  The structure isn't applied, and the report says why, when something can't be followed: an
  object lists others and says which it shows but isn't recognized, a container holds itself,
  has a placement we can't read, lists or repeats too much, lists a group, or stores a shape of
  its own beside its parts. A file saved by Assembly3 may well store such a shape on its
  assemblies; we haven't been able to check. The parts and their positions then convert as they
  would without this support, no attachment becomes a joint, and the report has added lines.
  A Draft link array is not taken for an assembly. Another add-on's object that lists others and
  says which it shows gets a report line.
  An Assembly4 attachment becomes a rigid joint when both coordinate systems are in the file
  and they put the part exactly where it is stored. Any other attachment is named, as is one
  whose part isn't written as a component, and the part stays where it is stored.
- **Feature history**, when every feature maps: sketches, pads, simple, counterbored and
  countersunk holes, constant-radius fillets, equal-distance chamfers, and revolutions,
  replayed and checked in SolidCraft like a Fusion history. One-sided partial solid
  revolutions keep their sweep side, including `Reversed`, which cadmpeg folds into the
  axis direction, when the selected profile bounds prove one side of the axis (see
  [revolve coverage](guide.md)). Through-all holes omit their inactive drill point on every
  supported target. Blind and to-face entry recesses keep their point on SolidCraft 0.22.1
  and newer. Thicknesses (shells), bounded entry recesses with drill points on older
  targets, and unproven revolution sweep sides stop the history; the original geometry
  stays visible, and the report names the first blocker.
  [Other PartDesign steps](#other-partdesign-steps) says what else maps.

### Other PartDesign steps

A slanted pad or pocket, a Boolean, and a primitive SolidCraft has no feature for need a target
of SolidCraft 0.60 or newer. When a target is too old for a step, the original geometry stays
and the report says which version to choose. A pad or pocket that ends at a face also needs
`solidcraft-cli`, which proves that face.

| Step | Stays editable | Stops the history |
|---|---|---|
| Pad and pocket | One length, two sides, symmetric, through all, up to the first or last face, up to a face with or without an offset, and a direction of its own | A slanted direction with two sides, a taper, or a limit other than a length; an offset from the first face, the last face, or a shape |
| Draft | From a flat face or a datum plane, either way round, on one or several faces | A pull direction of its own |
| Groove | An angle, symmetric, a full turn, and through all | |
| Subtractive loft | Smooth, or ruled through any number of sketches | |
| Helix | Additive and subtractive | |
| Box, cylinder, cone, sphere, torus, ellipsoid, prism, and wedge | Additive and subtractive, in any position, and with their partial angles | See below |
| Boolean | Fuse, Cut, and Common with another Body | See below |

- **A face named only by its number.** FreeCAD saves a picked face as, for example, `Face4`.
  When the reader cannot match that name to a face of the model before the step, the report says
  the face `is named in the file, but not matched to a face of the model before it`, and the
  history stops there. A pocket up to a face of another step is a common case.
- **Primitives SolidCraft has no feature for** become a sketch and one extrude, revolve, or loft
  that keeps the step's name: a box at an angle, part of a cylinder, cone, sphere, or torus, an
  ellipsoid, a prism, and a wedge. A slanted pad becomes a sweep along a straight line. A ruled
  subtractive loft through several sketches becomes one loft for each pair of neighbors.
- **Primitives that stop the history:** an ellipsoid with three different radii, a cylinder or
  prism that leans by its first or second angle, a wedge that narrows to an edge or a point,
  and a torus whose tube reaches its own axis.
- **An offset from the first face, the last face, or a shape** is in the document, but the reader
  does not state it, so such a step stops the history instead of ending in the wrong place.
- **A Boolean** puts the steps of the Body it uses just before it, and each step changes only the
  body of its own Body. A used Body that the document hides, as FreeCAD's Boolean command does,
  is consumed by the Boolean, also along a chain of Bodies. One that the document shows, or any
  used Body when hidden bodies are included, stays in the design beside the result. A Body used
  by two Booleans, a Common with several Bodies, several used Bodies of which only some are
  hidden, and a pattern or mirror beside a used Body stop the history. On a target
  older than SolidCraft 0.60, the history stops at the first step that could reach both Bodies.
  In a part of an assembly, a Boolean with another Body stops that part's history.

- **Part workbench objects**, when the document holds no PartDesign Body or assembly beside
  them: boxes, cylinders, cones, spheres, and tori; `Cut`, `Fuse`, `Common`, and `MultiFuse`;
  `Extrusion` and `Revolution` of a sketch; and `Compound`. Each keeps its sizes on its own
  step. See [Part workbench trees](#part-workbench-trees).

### Assembly workbench joints

| FreeCAD joint | In SolidCraft |
|---|---|
| Fixed, Revolute, Slider, Cylindrical, Ball | Rigid, revolute, slider, cylindrical, ball |
| Parallel, Perpendicular, Angle | Parallel, perpendicular, angle |
| Distance between two flat faces | Planar, at that distance |
| Distance between a flat face and a corner, or a straight edge | Point on plane, or line on plane, at that distance |
| Distance of 0 between two corners, a corner and an axis, or two axes | Ball, point on line, or cylindrical |
| Gears, Belt, Screw, and Rack and Pinion | A motion link between the joints its two parts move on |

- Revolute, slider, and cylindrical joints keep their current position and their limits, when
  both ends of the limit are on. A limit with only one end on is left out and named, as is one
  the current position lies outside. An angle limit can reach past half a turn, such as 0 to
  270 degrees.
- A joint keeps its connectors' offsets, whether they are attached or detached, and its
  direction when it is reversed. A suppressed joint stays suppressed.
- A joint inside a sub-assembly moves its parts inside it. A part the sub-assembly grounds is
  held to the sub-assembly by a rigid joint, so the two move together. A joint to a part inside
  a rigid sub-assembly moves the whole sub-assembly, as it does in FreeCAD.
- A joint to a part inside a flexible sub-assembly (**Rigid** off) moves that part inside it,
  not the whole sub-assembly, as it does in FreeCAD.
- A part placed more than once through links gets the joints of each place.
- A coupling becomes a motion link when each of its parts has one hinge or slider on the
  coupling's axis, and both move against the same part. Otherwise it is left out and named, and
  the parts move on their own.
- These are not supported yet: Distance joints that hold two axes or two points apart, hold a
  point away from an axis, or measure between other shapes; a joint straight to a part of
  another file; and a suppressed coupling. A joint whose parts are not where it holds them in the
  file, such as a hinge whose two axes are apart, is left out as well: solve the assembly in
  FreeCAD, save it, and convert it again.

The report names each joint it leaves out or changes by its name in FreeCAD, such as
`joint "Lid hinge"`. The parts stay where the file places them.

Hidden container visibility takes precedence over a child's own shown flag, including
nested Parts, groups, and PartDesign Bodies. A body hidden only by its source container can still supply a separately shown occurrence.

Unused binders and datum helpers do not block feature history. They are reported as
`not_needed`, with an Info note: `helper not converted: nothing uses it`. Suppressed later
features do not count as consumers. A used datum point or coordinate system needs no
separate feature when the dependent sketch carries its resolved plane or a pattern carries
resolved axes. Resolved datum constructions can carry earlier helpers in the same way.
Other uses keep the history flattened with a specific placement reason.
A simple binder over a resolved construction plane can likewise be carried in its attached
sketches. A binder used by a later feature remains a blocker when its source geometry
reference is not resolved; the report says `a binder used by a later feature is not mapped yet`.
A linked copy in another modeling root keeps the earlier primary history as a partial
history; the other root retains its original geometry.

MultiTransforms containing resolved mirrors require a target of SolidCraft 0.25 patch 1 or newer
when a stage patterns or mirrors an earlier stage. Older targets report
`needs SolidCraft 0.25 patch 1 or newer` and keep the original geometry. Single-stage mirrors
and patterns still map on every supported target. These MultiTransforms keep their stage
order as a chain of SolidCraft
mirror and pattern features. Each stage repeats the complete instance set from the previous
stage. Full-turn polar patterns with a repeated seed endpoint keep every distinct location
once. Replay checks body count, volume, and area against the stored original; a chain that
cannot reproduce it falls back to geometry with the replay reason. Unresolved mirror planes,
body-seeded composite mirrors, and progressively scaled stages remain unsupported.
An attempted replay that cannot finish also keeps the original geometry for these chains;
with verification off or no usable CLI, history remains unverified.

Some polar patterns referring to the document's Z axis currently receive another axis or
an incorrect endpoint from the decoder. These do not have verified editable history yet.
Replay differences and unfinished replay checks of repeated full-turn endpoints fall back
to geometry, as reported. With verification off or no usable CLI, history remains unverified.
The endpoint mapping does not repair a misdecoded axis or instance set.

### Part workbench trees

A Part document is a tree of objects, and a SolidCraft history is a line of steps. Dutchman
arranges the tree by what each object uses:

- An object comes after its inputs. A Boolean changes the body of its base, so the base's step
  makes the body the document shows in the end.
- An object that another Boolean uses again stays as a tool, or is copied first when the
  Boolean would change it (`A copy`). A copy needs a SolidCraft 0.45 or newer target.
- A placement of a Boolean, an extrusion, or a revolution becomes a move after it
  (`Common placement`). So does the placement of a box turned off the model axes, and of a
  torus about an axis other than Z. These moves need SolidCraft 0.45 or newer too.
- A compound joins its objects into one body. That keeps the shape only when they neither
  touch nor overlap. Dutchman compares the boxes around them, from the sizes and positions in
  the file. When the boxes do not show the objects apart, the report says so, and the join stays
  only if a SolidCraft check matches the result with the original. Without that check, the
  history stops at the compound. An extrusion or a revolution has no box here, so a compound
  that holds one is never shown to be apart, however far apart its objects are.
- A hidden object that no shown object uses is left out, with an Info note. A shown object
  that has no shape, such as a fillet that fails to compute, is refused.
- An object that is refused while the tree is arranged, such as an unsupported primitive or a
  Boolean of a sketch, stops only the objects that use it. The others come first in the
  history, and the report names the object and its reason. The document's original geometry
  then stays visible, with the finished steps as a partial history.
- A step that is refused later, while it is written for SolidCraft, stops every step after it.
  So do a copy or a move before SolidCraft 0.45, and a compound join that no check compared.

In such a tree these are not supported yet, and the report gives the reason: a cylinder or a cone that turns
through part of a circle, a skewed cylinder, part of a sphere or a torus, other primitives (wedge, ellipsoid,
prism, and plane), a `MultiCommon` of more than two objects, a Boolean that uses imported or
copied geometry, objects beside a PartDesign Body, and fillets and chamfers of Part objects.

Whole-sketch hole placements exclude construction geometry, including reference origin
points. Explicit entity selections can still use construction points or circle centers.

Native edge picks saved by FreeCAD 1.1.4 can use their resolved design edge when a
single stored dependency evaluation contains that exact edge. Dutchman still checks
the sampled geometry against the rebuilt body; missing or ambiguous matches keep
the final imported shape and explain which binding could not be established.

Dutchman 0.5.0 to 0.6.0 keep only the shape of FreeCAD fillets and chamfers. They aren't
editable there. The report names each one.

Fillets and chamfers need resolved named edges of their base feature's stored shape,
before the blend. FreeCAD 1.1.4 native picks without a stored name or witness also
bind when their resolved edge identifies exactly one stored input edge.
Dutchman preserves those edges when it removes the hidden intermediate shapes. It accepts
straight edges and open circular arcs only when their midpoint identifies exactly one edge
on SolidCraft's replay at that step, with matching ends and length. An ambiguous pick, a
missing base shape or another unsupported curve stops the editable prefix, with the
reason reported. When targeting SolidCraft 0.44.1 or newer, a closed circular rim
also maps if its seam, opposite midpoint, and tangent describe a circle, and rebuilt arc
pieces cover that circle exactly once on one body. The proof compares plane, radius, and
angular coverage rather than seam endpoints, then picks each rebuilt piece. An additional
SolidCraft edge measurement must confirm its circular carrier and plane, with an analytic
length; the seam and opposite midpoint cannot determine that plane alone. Closed splines
that do not satisfy this circular proof remain unsupported. Older targets retain the
original geometry with the reason that closed input circles need SolidCraft 0.44 patch 1
or newer. This requires a SolidCraft CLI to replay the history; `--no-verify` cannot
prove blend edges. Final-body edge numbers are never substituted for base-feature edges.

Sweep paths selected as connected open chains of topological edges map for SolidCraft 0.44 and newer
when every edge belongs to one earlier stored dependency result. A wire owned by an
earlier sketch resolves to that sketch only when every selected edge matches an entire
mapped curve, including an arc's midpoint, tangent, and length. Other paths must match
the input geometry on replay, in source order on one rebuilt body. Topological
guide rails, closed paths without a proven start and traversal direction, paths without
an earlier stored result, and unsupported curves remain named
blockers. Older targets keep the original geometry with a version reason.

A history using these edge paths stays hidden beside the
original unless the full comparison succeeds. This also applies when checking is off
or the original cannot be measured soundly. The original position and shape remain
visible, and the report explains the unverified check. Other histories keep their
existing verification behavior.

FreeCAD signed horizontal and vertical sketch distances convert to positive dimension
magnitudes at their solved positions. Their signed parameters and expressions remain
available; a dependent magnitude parameter drives each negative distance in SolidCraft.
Unnamed positional sketch parameters keep stable one-based `ConstraintN` labels, so
expressions and signed-distance bindings remain editable.

## Sketches made with carbon copy

FreeCAD stores a carbon copy as ordinary lines and constraints in the new sketch. The copy
converts like any other sketch: on its own plane (parallel or rotated), with
construction lines kept as construction lines, and with lines added to the copy closing the
profile. The only link FreeCAD keeps to the original sketch is an expression on each copied
dimension, such as `Sketch.Constraints.Width` for a named one and `Sketch.Constraints[10]` for
an unnamed one. Both become shared SolidCraft parameters: change the dimension in the original
sketch, and the copy follows. As in FreeCAD, lines added to the original later don't appear in
the copy.

A copied dimension keeps its own saved value when it names a constraint that isn't there, or
when it is nothing but one reference by position and the file saved the two with different
values. The report then says how many dimensions of the sketch no longer follow the original
(`freecad/sketch-copy`). We compare saved values only there: a reference by name, and a
position inside a longer expression such as `Sketch.Constraints[10] * 2`, are followed as
FreeCAD wrote them.

## Spreadsheet parameters and expressions

Numeric spreadsheet cells become editable SolidCraft parameters. Aliases keep their names;
unaliased cells include their sheet name, with punctuation replaced by underscores
(`Sheet.A1` becomes `Sheet_A1`). When a feature property has the same name as an alias, the
alias keeps it, and the property becomes `Length_2`. Formula cells (`=Width * 2 / 3`) stay
formulas. A cell that holds an area, a mass, or another quantity SolidCraft parameters do
not have is left out and named in the report. Text and empty cells are omitted silently. An unused numeric cell is retained with
an `Info` note; the spreadsheet grid and formatting are not reproduced.

Expressions such as `Parameters.plate_w / 2` bind to the parameter owned by the named
object, including cell addresses and aliases. Renamed parameters remain linked through
formulas. Length units such as `mm` and `in`, angles in `deg`, arithmetic, `pi`, and supported
functions such as `min`, `max`, `abs`, `sqrt`, and degree-based trigonometry remain live.
FreeCAD's `log` is the natural logarithm, so it is written as `ln`, and its constant `e` as
`exp(1)`. Unsupported functions (`cbrt`, `cosh`), conditionals (`? :`), unresolved or
ambiguous references, and cycles use the saved scalar value when available, with a specific
reason. FreeCAD binds a sign tighter than a power and takes powers from the left, so its
`-2^2` is written as `(-2)^2`, and `2^3^2` as `(2^3)^2`. A formula that sets a whole number,
such as a pattern's count, is written with `round()`, as FreeCAD rounds it, unless it is a
number or names another whole-number property. A plain or whole number set from a length or an
angle, such as `Sheet.Width / 7`, keeps its number. The saved value is also used when
SolidCraft would read the formula as another one: `mod`, and a power after a unit
(`4 mm ^ 2`). Every other formula is evaluated as SolidCraft does and compared with the saved value; if they
differ, the saved value is kept, and the report gives both. A formula cell that the file
states no value for has nothing to compare with: it is written, and the report names it. A formula with neither a
supported expression nor a scalar value is dropped with that reason.

A document with several bodies outside an `App::Part` has no one order for its parameters yet:
its variables, spreadsheet, and expressions are left out, sizes keep their saved values, and
the report says so. Put each body in its own `App::Part` to keep them. The parts then share one
parameter for each cell, and for each dimension that one part reads from another, so a changed
value changes every part that uses it.

These sizes are written as the parameter that sets them, so a changed cell changes the model
as it does in FreeCAD:

| Feature | Sizes |
| --- | --- |
| Sketch | Named and numbered dimensions, including those that read another sketch's dimension (`Sketch.Constraints.Width / 2`) |
| Pad, Pocket | Length of each side |
| Hole | Diameter, depth, the counterbore's or countersink's diameter, depth, and angle, and the drill point's angle |
| Linear and polar pattern | Occurrences, and the length, angle, or offset |
| Revolution, Groove | Angle, except a full turn |

A hole depth that FreeCAD measures to the drill point becomes a formula of the depth, the
diameter, and the angle, since SolidCraft measures to the shoulder. A pattern that states its
whole length gets the spacing `Length / (Occurrences - 1)`. Hole, pattern, and revolution
sizes need SolidCraft 0.60 or newer; older targets keep the numbers. A size you typed into
the feature, with no reference to another parameter, stays a number.

Expressions on other properties, such as a fillet radius, a thread depth, or a placement,
keep the saved value, and the report names each one. So do the patterns inside a
MultiTransform: the decoder does not state their parameters. Object-label
references also need an unambiguous decoded label identity. A verified initial volume checks the saved shape; it does not prove that
all source dependencies remain editable. Check the resulting geometry after editing a
parameter. A flattened design retains only parameters needed by its reference sketches.

## Variable sets and added properties

The properties of a variable set (`App::VarSet`, added in FreeCAD 1.0) become SolidCraft
parameters, also when the set is inside an `App::Part`. A property you added to another object
becomes one when an expression uses it. Each keeps its name, its unit, and its documentation
as the parameter's comment. The expression that sets a property stays live.

| Property type | SolidCraft parameter |
| --- | --- |
| Length, Distance | A length in millimeters. |
| Angle | An angle in degrees. |
| Float, Precision, Integer, Percent | A plain number. |
| Bool | None: a SolidCraft parameter cannot hold a yes or no value. The report names the property and its value. |
| Any other type, such as Area or String | None: not supported yet. The report names the property. |

When two objects have a property of the same name, each parameter has its object's name in
front: `Width` in the sets `Plate` and `Trim` becomes `Plate_Width` and `Trim_Width`.

Expressions such as `VarSet.Width / 2`, `<<Plate sizes>>.Width` (the object's label), and
`Width` or `.Width` (a property of the same object) follow these parameters, so a changed
parameter changes the sketches and features that use it. An expression that cannot be linked
keeps its saved value, with the reason in the report. That includes a label two objects share,
a path into another document, and a part of a property, such as `VarSet.Offset.x`.
Variable expressions are translated and checked as
[spreadsheet formulas](#spreadsheet-parameters-and-expressions) are.

When several bodies use a property, there is still one parameter, so changing it changes
every one of them. Each body must be in its own `App::Part`. Variables are left out of a
document with several bodies outside an `App::Part`, and the report says so. A dimension that
reads another body's sketch stays linked to it.

## Helix features

Constant-radius AdditiveHelix and SubtractiveHelix features keep their sketch profile,
axis, pitch/height/turn law, handedness, reversed direction, and join/cut operation as
sketch-profile coils when the target is SolidCraft 0.25 patch 1 or newer. Choose a target with
`--solidcraft-version x.y.z` on `convert`, `convert-all`, or `watch` (at least 0.18.2).
The default is the found CLI's version, even with `--no-verify`, else the default (currently 0.60). The rolling 14-day window is currently
0.58–0.69. Targets before 0.25 patch 1 block the helix with
`needs SolidCraft 0.25 patch 1 or newer` and the target version, preserving the original
geometry. Resolved feature parameter
bindings drive the coil dimensions; dimensions without bindings keep their values.
Spreadsheet parameters follow the usual expression/value fallback. Conical helices and
flat spirals are not supported yet: SolidCraft's sketch-profile coil has no cone angle or
radial growth. Replay verification still applies, including fallback when a profile or
Boolean operation cannot rebuild.

## External geometry in sketches

A sketch that uses edges or corners of the part as external geometry stays editable, with its
constraints to them. Each reference becomes one of two things:

- **A live projection.** When SolidCraft's rebuild before the sketch has exactly the edge or
  corner the FreeCAD file names, the sketch projects that edge or corner and follows it. A hole
  8 mm from a side stays 8 mm from it when the part gets wider. This covers straight edges,
  full circles and arcs parallel to the sketch, edges at right angles to it, and corners. It
  needs SolidCraft 0.60 or newer and its command-line tool during the conversion.
- **Held geometry.** Otherwise the curve is held where FreeCAD saved it. The part and its
  dimensions are right, but the curve does not follow later changes to the model. The report
  names each reference, such as `Pad.Edge7`, and says why (`history/projected-geometry-held`).

FreeCAD's *defining* external geometry can be part of a profile, and works the same way. Where
a drawn curve ends on a defining edge without a coincidence constraint, nothing says the two stay
together: the edge stays joined to the drawing, does not follow the model, and the report names
it. Add the coincidence in FreeCAD to have it followed. Two defining edges that meet also stay
together: unless both can follow the model, both are held.

An edge is held, for example, when a feature between the referenced one and the sketch changed
it (the sketch names `Pad.Edge7`, and a chamfer took that edge away), when its curve is of
another kind, when it is a section of a face rather than a projection, or when the file keeps
no names for the part's edges.

A reference that the FreeCAD file marks as missing is held too, under its own code
(`history/projected-geometry-broken`). FreeCAD does not keep a name we can read for it, so the
report gives its place in the sketch. Repair or delete the reference in FreeCAD, then convert
again.

## Periodic sketch B-splines

Uniform periodic (closed) sketch B-splines map exactly when CADIR supplies the full knot
vector and its corresponding poles. Dutchman inserts endpoint knots to clamp the active
parameter interval without changing the curve, and shares the seam point in SolidCraft.
Equal-weight rational splines map the same way. Clamped splines with nonuniform spacing
or repeated interior knots become chains of exact spline pieces, up to 200 pieces, with
shared endpoints. Uniform splines stay one spline. Unequal weights remain unsupported
because SolidCraft control splines have no weights.

The CC0 FreeCAD 1.1.4 recipe fixtures N04a and N04b currently stop before this mapping:
cadmpeg's sketch reader passes FreeCAD's compact periodic knots and poles directly to CADIR,
which requires a full knot vector. Native periodic sketch decoding needs normalization in
cadmpeg; Dutchman does not decode or repair native spline data. Synthetic CADIR tests cover
the mapping and a closed-profile extrusion in SolidCraft independently of that reader gap.

## Building with FreeCAD

FreeCAD support is the `freecad` cargo feature of `dutchman` and `dutchman-gui`, on by
default. Converting a `.FCStd` input in a build without it exits with code 1 and says:

> FreeCAD documents need a build with FreeCAD support (the `freecad` feature);
> Dutchman's release builds convert them: https://dutchmancad.xyz/download

This message appears on stderr, or in `error.message` with `--json`. Download a release
build from that link to convert FreeCAD documents. To build without FreeCAD support:

```sh
cargo build --release -p dutchman -p dutchman-gui --no-default-features
```

## Testing without FreeCAD

The FreeCAD fixtures in `crates/dutchman-core/tests/fixtures/` are cadmpeg's corpus
documents, authored in FreeCAD 1.1.1 by the cadmpeg project and dedicated to the public domain
(CC0-1.0). See that folder's README for where each came from.

## Writing rebuild macros

`--to freecad` writes a `.FCMacro` independently of `.FCStd` input support.
`--to fcstd` runs FreeCAD to save and verify a native document; `--to freecad --verify`
checks a macro without saving a native document. See
[FreeCAD output](#freecad-output-experimental) for coverage, fallback, and execution.

The writer is Rust and emits calls to FreeCAD as an outside Python program. It does not
link or vendor FreeCAD. Its interface references are the public
[Sketcher scripting](https://wiki.freecad.org/Sketcher_scripting),
[Part scripting](https://wiki.freecad.org/Part_scripting),
[Pad](https://wiki.freecad.org/PartDesign_Pad),
[Revolution](https://wiki.freecad.org/PartDesign_Revolution),
[Linear pattern](https://wiki.freecad.org/PartDesign_LinearPattern),
[Group](https://wiki.freecad.org/Std_Group) documentation, and the
[public API reference](https://freecad.github.io/API/). No FreeCAD implementation source is
needed to generate or test the macro text.

Partial rebuilds retain the longest mapped prefix and every mapped sketch in a hidden
**Rebuilt history (partial)** group. When that prefix differs from the final body, the
embedded STEP is the visible result and the report says `rebuilt N of M features; kept
as reference`. Only the final shape participates in verification; reference features do
not add bodies or volumes. This output remains experimental; it is verified only when FreeCAD runs it headlessly
(`--to fcstd` or `--verify`).

The synthetic macro regression tests can also run in a prebuilt FreeCAD command-line
binary when `FREECAD_CMD` names that executable, including a final-volume check beside a
hidden partial rebuild.

Assembly output also follows the public [Assembly workbench](https://wiki.freecad.org/Assembly_Workbench),
[joint properties](https://wiki.freecad.org/Assembly_CreateJointFixed), and
[grounding properties](https://wiki.freecad.org/Assembly_ToggleGrounded) documentation.
The Assembly object, the `JointObject.Joint`, and `JointObject.GroundedJoint` constructors, and
`solve()` were exercised through the installed FreeCAD 1.1.4 runtime on synthetic parts.
Only runtime calls, properties, and signatures were inspected; no FreeCAD source was read.
The unit tests include joint data assertions and a hinge golden. Set `FREECAD_CMD` to a
FreeCAD command-line executable (or a wrapper accepting `-c CODE`) to run the synthetic
macro checks for every mapped joint family, including hinge and slider motion about their
own axes, a sub-assembly solved inside its assembly, grounding, limit clamping, and volume
preservation. Joint coverage and specific fallback cases are listed in the guide.

Headless measurement and saving use the public [topological data scripting](https://wiki.freecad.org/Topological_data_scripting)
and [FreeCAD scripting basics](https://wiki.freecad.org/FreeCAD_Scripting_Basics) APIs:
`Shape.Solids`, `Volume`, `BoundBox`, document `recompute()` and `saveAs()`.

## TechDraw pages in the SolidCraft design

Converting a document with TechDraw pages to `.sc` also writes its pages into the design as a
SolidCraft drawing (SolidCraft 0.47 or newer): each page becomes a sheet with its paper size,
and each view is drawn from the converted model with its direction, scale, and place. A view
that is not in a projection group keeps its rotation on the page: it is written turned by the
same angle.

A projection group's views keep their links. The group's front view becomes a base view and
every other view of the group is projected from it, on the side the page shows it, with the
drawing set to the group's first- or third-angle projection. A projected view takes its parent's
scale unless it has one of its own, which is set on it. A view lined up with the front view stays
lined up; one placed elsewhere keeps its place. Moving or rescaling the front view in SolidCraft
then carries its projected views with it.

A group view is written as a base view of its own, keeping its direction, place, and scale,
with an Info note `drawing.view.written_as_base` saying why, when:

- it does not look at the model from the left, right, top, or bottom of the front view, or is
  turned on the paper from the way the front view projects it,
- it is not on the side of the front view that the projection angle puts it, or neither the
  page nor the views' places say which angle the group uses,
- the page has groups in both angles, and this group uses the one not set on the drawing (a
  SolidCraft drawing takes one angle),
- its front view was not written, or SolidCraft would not project it.

A rotated group view is projected without its rotation, with `drawing.view.rotation_dropped`.

A view drawn in perspective (`Perspective` on) is written orthographic from the same direction,
with `drawing.view.perspective_dropped`: SolidCraft drawing views have no perspective.

A free text annotation (`DrawViewAnnotation`) is written as a note on its sheet, centered on
its place on the page, one line per line of its `Text`. Its text size becomes the note's
capital letter height (0.7 of the text size, kept between 0.5 and 100 millimeters); its font,
color, line spacing, and style are not carried, and SolidCraft's drawing font is used, which
one Info `drawing.note.style_not_carried` says. A rotated note is written level, with
`drawing.note.rotation_dropped`. A note whose text or place was not read, that has no text,
or that is longer than 10000 characters is left out with `drawing.note.not_written`, and a
note SolidCraft refuses is left out with `drawing.write.refused`; the other notes are still
written.

Dimensions and the other annotations are still omitted from SolidCraft drawings. Each omitted
object has its own loss entry: dimensions distinguish missing semantic records, missing
model references, ambiguous records, and references whose mapping to saved SolidCraft geometry
names is not supported yet. A measurement or paper anchor alone is insufficient for an
associative dimension. Rich text annotations, balloons, manufacturing symbols, images and
leaders identify the unsupported content separately with `drawing.annotation.unsupported`.

## TechDraw to DXF

```
dutchman convert part.FCStd --to dxf
dutchman convert part.FCStd --to dxf --page Page -o front.dxf --json
dutchman convert part.FCStd --to dxf -o existing-directory
```

One ASCII DXF R2000 (`AC1015`) is written per page with `$INSUNITS=4` (mm) and
metric measurement. Names are `part-<object name>.dxf`, in source page order;
`--page` uses the source object name, not its displayed label. Names are limited
to 100 ASCII letters, digits, underscores, and hyphens; other characters become
underscores and collisions get numeric suffixes, also on case-insensitive systems.
A selected page with an explicit file path uses that exact path. An unselected
file path supplies a base: `-o drawing.dxf` writes `drawing-Page.dxf`, etc.
An output directory must already exist. An existing page file is never replaced:
the page takes the next free name (`part-Page (2).dxf`) unless `--replace` is set. All pages are encoded and
existing outputs checked before publication; an I/O failure while publishing
multiple files can leave earlier pages written. A document without a TechDraw
page returns a clear error. Pages without a 3D body can be exported.

| Source IR | DXF and report |
|---|---|
| Page sheet | Millimeter page limits; page coordinates are written at 1:1. |
| Page, projection group, and clip listings, and template links | Determine page membership and place each view and annotation through the listings it sits in. |
| View curves | Exact lines, circles, and arcs, scaled and rotated about the view origin; polylines are written as polylines, ellipses as sampled polylines, and non-periodic NURBS curves as splines. Each view has a layer; hidden curves use a HIDDEN line type, and center lines use CENTER. Cosmetic curves have separate layers. |
| Dimension measurement, kind, replacement text, tolerances, and reference anchors | Labels on DIMENSIONS, with verified measurements in mm or degrees. Linear and radial anchor pairs generate conventional lines and open arrows; these are not the saved source layout. Angular dimensions and missing anchors keep text only, with a loss; dimensions are not associative DXF DIMENSION entities. |
| Template primitives and resolved text | FRAME geometry and TITLE_BLOCK text, directly in page coordinates. Unpositioned editable fields are reported. |
| Annotation text, position, and text style | One TEXT or MTEXT entity per nonempty line on ANNOTATIONS; blank line spacing is preserved. Neutral physical height is kept, with 2.5 mm as fallback and line spacing at 1.4 times height. Font family, alignment, and rich styling are reported as losses. |
| Drawing visibility, with agreed `ViewPresentation.visible` as fallback | Hidden objects are left out with Info notes; conflicting flags are Degraded; page UI visibility does not filter selected pages. Curve display visibility is separate from its hidden-line class. |
| Unsupported objects, resources, parameters, and relationships | Specific losses; unassigned drawing objects are reported at conversion level when exporting every page. |

The encoder supports LINE, ARC, CIRCLE, LWPOLYLINE, exact polynomial/rational
SPLINE (degree 1–10 with explicit knots/control points/weights), and TEXT/MTEXT.
Unicode text is ASCII escaped. No model projection or native/SVG parsing is done
in Dutchman. View edges absent from the neutral model, unsupported text styling,
and dimension decoration that cannot be carried are reported explicitly.
Layer entity counts and losses appear in `pages` in the JSON report; decode
losses remain at conversion level. Declared layers can be empty.

The CC0 fixtures include the original synthetic pages made with
`crates/dutchman-core/tests/fixtures/techdraw.py` and cadmpeg's documented
TechDraw corpus. Tests read committed files and require neither FreeCAD nor a
Python DXF reader. No CAD implementation source is used for drawing mapping.

## FreeCAD output (experimental)

**Experimental.** The macro, its options and what it rebuilds may change between releases,
including the headless verification result. Keep the original design for comparison.

Write a self-contained FreeCAD rebuild macro instead of a SolidCraft design:

```sh
dutchman convert in.f3d --to freecad -o out.FCMacro
```

The positional output path still works. `convert-all --to freecad --out-dir DIR` writes
`.FCMacro` files; the desktop app's **Output format** choice offers **FreeCAD macro** too.
This output works independently of the `freecad` feature used to read `.FCStd` inputs.

The macro makes a Body for each placed part, preserving nested assembly placements. It
uses Dutchman's existing history mapping and timeline order to rebuild planar sketches
(lines, circles, arcs, ellipses, and supported B-splines), constraints, pads, and pockets,
full-turn or symmetric revolves, unguided lofts, sweeps, simple holes, linear and circular
feature patterns, spheres, tori, and coils. Numeric feature values are retained; a dimension
driven by a parameter is built with that parameter's solved value. A parameter object keeps
evaluated scalar values and source expressions as text; source expressions are never executed. Coils are rebuilt with Part geometry and stored as a feature, with
numeric properties; editing those properties does not recompute the coil.

When a later feature cannot be rebuilt, the macro keeps the longest mapped prefix and
all mapped sketches in a hidden group named **Rebuilt history (partial)**. The embedded
STEP remains the visible final shape when the prefix differs; reference features are not
included in the final shape's measurements. The report says `rebuilt N of M features;
kept as reference` (sketches count as features; suppressed and organizational features do
not). Later body-building features are blocked, with their reasons; later mapped sketches
remain hidden references. Partial histories are still experimental and unverified.

A part that ends as several bodies is rebuilt as one Body per body: a new-body feature opens a
Body, a pattern goes to the body holding its features, a cut or hole to every body it removes
material from, and any other feature to the first body it joins without leaving a separate solid.
A feature that makes several bodies at once, or that fits no body, keeps the part as STEP.

A part whose history cannot be rebuilt is kept as an embedded STEP solid or surface in a
Body. Examples include unresolved source selections, intersect operations, fixed-orientation,
guided, twisted, scaled, or binormal sweeps and lofts, lofts ending at a point, extrudes from
or to a point or face or with taper, counterbored, countersunk, or face-ended holes, coils
about an axis other than Z, hollow coils beside other bodies, two-direction patterns, and combines across bodies. The report gives one result per source feature, including the reason each feature
was not rebuilt. `--import-only` keeps every part as STEP and leaves out joints.
Assemblies retain placements and rebuild supported joints as described below.
Pattern counts are limited to 10,000. Solid lines drawn corner to
corner across a profile taken whole (a center rectangle's diagonals, when the source does
not mark them construction) are left out of the padded profile, which is the same region.
Geometry whose STEP uses replicated trimming curves (`CURVE_REPLICA`) is refused, because
FreeCAD 1.1's STEP reader crashes on it.

Assembly workbench joints are experimental and exercised with FreeCAD 1.1.4. The fixed,
revolute, and slider joints the SolidCraft output writes are written to FreeCAD too, with the
same resolved parts, connector frames, frame sense, angles, and limits, through
sub-assemblies as well; so are the cylindrical, ball, planar, parallel, perpendicular, and
angle joints of a FreeCAD document. The limits of a slider joint are not written yet, and the
report says so. From other formats, between parts placed directly in the assembly, cylindrical, ball,
distance, parallel, perpendicular, and angle joints are also written; axis coincidence uses
a cylindrical joint, and an insert uses a revolute joint with its plane offset. Joint lookup
between directly placed parts follows the file definition's child order and prototype storage in CADIR,
independently of the occurrence arena's record order. Their
attachment offsets are kept, angular limits use degrees and linear limits millimeters, and
either bound may be enabled alone. FreeCAD's static solve preserves free coordinates; limit
properties are kept for the workbench rather than used to drive a pose during conversion.
For a single revolute joint with one of its parts grounded, the macro also provides
`drive_joint_angle(assembly, joint, degrees)`, which clamps the requested angle to the
stored bounds and solves the other part's new pose. Use the workbench's simulation tools
for chains and loops.

A sub-assembly whose parts are joined gets its own Assembly, solved before the one that
holds it; FreeCAD moves a sub-assembly as one body in its parent, so a moving joint from a
part outside it to a part inside it turns the whole sub-assembly, with a note. Explicit
grounding is retained. In each assembly, a joint chain nothing grounds gets one inferred
grounded part (the second side of its first joint, as in the SolidCraft output), named in
the report. Suppressed joints remain suppressed. External CADIR operands, subelement
operands, joints between a sub-assembly and a part inside it, suppressed grounding, limits
on fixed joints, driving parameter expressions, rack/pinion, screw, gear, and belt
couplings, plane coincidence, point-on-axis, tangent, and native joint families get
specific report notes. Their stored placements are kept.

The macro checks the solver result and every part's stored pose. If the Assembly API is
unavailable, solving fails, or a part moves during reconstruction, it removes the new
joints and puts each part back where it was placed, as the macro does without joints.
FreeCAD's report view gives the reason. Conversion reports remain unverified until the
macro runs.

Open the macro in FreeCAD with **Macro > Macros… > Execute**, or run:

```sh
freecadcmd out.FCMacro
```

The macro creates a new document. Save it as `.FCStd` from FreeCAD, or have Dutchman
run FreeCAD headlessly and write the document directly:

```sh
dutchman convert in.f3d --to fcstd -o out.FCStd
dutchman convert in.f3d --to freecad --verify -o out.FCMacro
```

`--to fcstd` always checks the result. `--to freecad --verify` checks the macro without
saving a native document; the macro remains self-contained. Both compare each part's
resulting solids with its embedded source STEP: solid count, volume (relative tolerance
0.01%, the same as SolidCraft), and bounding-box coordinates (0.01% of the part's span,
with a 1 mm minimum scale). Assemblies are compared in each part's local coordinates.
The report says `verified` when every part matches, or `differs` and identifies the part.
A runtime rebuild failure restores embedded STEP and reports the specific reason as a
loss and a `differs` result, even when the restored solid matches. Sheets, wires, and other
parts without solids are reported as not checked rather than verified.

Without running FreeCAD, the macro's report still says what became of the history.
- A macro that rebuilds the whole history is `unverified` until it is run.
- One that keeps an editable prefix before a feature it can't rebuild is
  `mode: partial_history` and `partial`, and the reason names that feature. Running FreeCAD
  leaves this result as it is, since the full history was not rebuilt.
- One that keeps no body-building feature of a source history is `flattened`, with the reason.
- `not_applicable` is only for a source with no history, or `--import-only`.

Discovery uses `FREECAD_CMD` (one executable path, or the Flatpak form
`flatpak run --command=FreeCADCmd org.freecad.FreeCAD`; no shell is involved),
then `freecadcmd` or `FreeCADCmd` on `PATH`, the standard `/Applications/FreeCAD.app` or
`~/Applications/FreeCAD.app` bundle's `Contents/Resources/bin`, then an installed
`org.freecad.FreeCAD` Flatpak. Flatpak receives access only to the temporary execution
folder in addition to its existing permissions. `--freecad-timeout SECONDS` defaults to
300; the process is killed on timeout. Native output fails when FreeCAD cannot run or
produce measurements. A macro still writes successfully with verification `unverified`
and reason `not checked: FreeCAD not found` when discovery finds no installation.
`convert-all` forwards these options to each conversion worker.

No FreeCAD installation is needed to generate a macro without `--verify`. Original STEP
geometry remains in the document, hidden after a successful rebuild. The macro compares
rebuilt geometry with STEP; a rebuild failure or difference restores the original and
prints a warning in FreeCAD's report view. Temporary execution and STEP files are removed.


A clean cadmpeg native decode does not guarantee a lossless STEP restatement. Check the
`step/` losses as well as the history blocker. SolidCraft import warnings about omitted
geometry or solids imported as surfaces are also reported by the final opening check,
even when its timeline reports success.

## What's left out

- External geometry that cannot follow the model is held where FreeCAD saved it, and the report names it. See [External geometry in sketches](#external-geometry-in-sketches).
- A dimension copied by carbon copy that cannot follow the original sketch keeps its saved value, and the report counts it. See [Sketches made with carbon copy](#sketches-made-with-carbon-copy).
- Spreadsheet grids, formatting, and text cells are left out. Numeric cells and aliases follow the parameter rules above.
- Expressions on properties other than [sketch dimensions and the listed feature sizes](#spreadsheet-parameters-and-expressions) are left out; the report names the object and the property, and the saved value converts.
- Yes or no properties and properties of unsupported types in a variable set are left out; the report names each one. See [Variable sets](#variable-sets-and-added-properties).
- Assembly3 constraints and elements, and Assembly4 attachments that can't become a rigid joint, are not supported yet. The parts stay where they are stored, and the report names each constraint and attachment.
