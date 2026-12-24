# SolidWorks rebuild macro volunteer checks

The experimental macro writer remains off by default. This developer checklist covers
what it writes; it does not enable a new public output option.

The writer accepts sketches on origin, offset, custom, and construction planes, with their
relations, dimensions, and parameters as global variables, and with lines, circles, arcs,
ellipses, splines (through points, over control points, closed, with tangent handles, or with
their own knots and weights), and conics; construction planes; extrusions of all or selected
closed regions (blind, symmetric, two-sided, through-all cuts, taper, start offsets, from a
face, up to a face, intersecting, and thin circles); revolves through a full turn,
symmetric, one way, or two ways; sweeps of a whole sketch along a path sketch and lofts
through whole sketches; boxes, cylinders, spheres, tori, coils about an upright axis, and
combined bodies; fillets (constant, or one radius for each edge),
chamfers, shells, and neutral-plane drafts; plain, drilled, counterbored, and countersunk
holes written as cuts; rectangular patterns (also with a list of spacings, an extent, centered copies, flipped
copies, and skipped copies; one pattern of two for each copy when the spacing is uneven, with the sizes kept
as numbers), circular patterns, patterns along a straight line,
and mirrors (all of features or of whole bodies); moves and copies of one body; splits of a
body by a plane and of a flat face; offsets of a flat face among square walls; an imported
body that comes with its STEP text, with the steps after it; scales of named bodies; cones;
wedges; pipes along one smooth open chain of lines and arcs; and domes on flat round faces. A part
may have several bodies. A
cosmetic thread changes no shape and is left out with a note. Faces that hold sketches,
modeled threads, deleted faces, target features, shells that open tangent faces,
patterns along curved paths, sweeps along the curves of several sketches, cutting sweeps,
cutting lofts, rails, variable fillets, ribs, domes cut into their body, an imported body
kept only inside the design file, and other feature families remain not supported yet. A refusal names the
feature, and the setting where one setting is the reason. A wedge slanted both ways has to
start a body of its own.

A step that has the name of an earlier step, compared without case, gets its id added to its
name in SolidWorks; the result file keeps the saved names.

Some saved settings change what is written. "All" profiles fill a loop inside another, so
only outer boundaries are drawn for the feature; "drawn material" keeps every contour. A
through-all cut goes to the side its saved distance points. A chamfer or fillet with
tangent chain off keeps to the picked edges. SolidCraft moves a hole's start along its axis
onto the first face; the macro does not, so it stops where the saved start is on no face.
For holes at sketch points, SolidCraft picks the side that has material, whatever the saved
direction says. The macro reads that side from the flat face at each start while it runs, and
stops where a start has material on both sides or on neither, or where the holes of one step
would drill opposite ways. Outlines that share a side are extruded as one outline; branching sketches with
arcs are not supported yet.
A pattern reads back which way SolidWorks made its axis and turns itself to match.

A new body is not merged and takes its saved name. An extrusion, revolve, sweep, loft, coil,
or hole that names bodies (`targets`, or else `participants`) is limited to them: they are
selected with mark 8 and the call's automatic scope is off. A join keeps the name of the
oldest body it took in. The macro stops at a join that touches nothing (SolidCraft keeps one
body of separate pieces), and at a split whose pieces' names cannot be told. Refused by name:
bodies the macro cannot name, `*component:` entries, an intersecting step on several named
bodies, repeats of steps limited to some bodies, and the names of a step that
makes several bodies at once. A converted native file with more than one body is still
refused. Ribs are refused because where a wall ends depends on the faces it meets.

Every macro ends with one message. With the finished shape, it says whether the part matches
it: the body count, total volume, area, and box, and with several bodies each body's volume
against one of the finished shape's, read from the STEP file beside the macro. A macro converted from another CAD file has the converted geometry beside it as a STEP
file, which it measures in SolidWorks and compares with. Any other macro says that nothing
was compared.

For a saved design with its finished shape, the history ends at the first step the writer
cannot write, or that fails while the macro runs. The macro then brings in the finished
shape from the STEP file beside it and names the step. The partial bodies are deleted or
hidden only after the STEP bodies are in the part; if the file cannot be read, the macro
says so and keeps them.

After each step that SolidCraft measured, the macro compares the body count, the volume
(within 1e-6, relative), and the box (within 0.001 mm), and treats a difference as that
step failing.

It writes `<macro>-result.json` beside itself, in the form `dutchman.rebuild-result/1`:
the design's name, `script_id` (SHA-256 of the macro without its `DUTCHMAN_SCRIPT_ID`
line), every step with its id, name, outcome, and reason, whether the finished shape was
brought in, the measured volume, area, box, center of mass, body count, and face count,
and the number of dropped constraints. The macro writes no other file and reads only the
STEP files beside it. It saves no SolidWorks document. Please attach the result file to a
report.

A relation or dimension that SolidWorks refuses, or that moves the sketch, is undone and
counted; it never stops the macro. Relations are still written for every sketch that has
them, which is acceptable while this output is off by default. Macros for sketches without
constraints contain none of this code.

The plain-text macros in `crates/dutchman-solidworks/tests/golden/` are synthetic,
authored in Rust tests, with no SolidWorks input file or vendor code. Their text tests
check generation without SolidWorks. Runtime geometry is **unverified** until volunteers
run them; no SolidWorks installation is available to the authors.

In SolidWorks, set a default part template, then run each `.swb` using Tools > Macro > Run.
If that SolidWorks version cannot run text macros directly, paste the text into a new VBA
macro module and report that extra step. Record SolidWorks version, whether the macro
finishes, volume in mm³ from Mass Properties, and the created feature count (exclude the
template's origin and planes). Check each feature remains editable.

| Macro | Expected volume (mm³) | Created features |
| --- | --- | --- |
| `pad.swb` | 20π ≈ 62.831853 | 2: sketch, boss |
| `slot.swb` | 1920 + 192π ≈ 2523.185789 | 3: sketch, two bosses |
| `pockets.swb` | 1920 + 188π ≈ 2510.619419 | 6: two sketches, two bosses, two cuts |
| `extents.swb` | 2000 − 2π ≈ 1993.716815 | 10: five sketches, two bosses, three cuts |
| `planes.swb` | 1240 | 6: three sketches, two bosses, one cut |
| `revolve.swb` | 145π ≈ 455.530935 | 6: three sketches, two revolved bosses, one revolved cut |

The slot is a 20 × 8 mm rectangle with radius-4 semicircular ends, extending from
Z = −2 to +10 mm. The pockets use a radius-1 circle at the origin on XY. The first cut
removes 3π mm³ toward +Z, and the second removes π mm³ toward −Z. Inspect sections to
confirm their endpoints at Z = +3 and −1 mm. This also checks the cut API's direction
convention: `IFeatureManager::FeatureCut3` reverses its default into-plane direction for
the positive profile normal. Lengths passed to the public API are meters; sketch XY
maps to the template's Front plane.

After each cut, expect volumes 1920 + 189π and 1920 + 188π mm³ respectively. Allow
0.001 mm³ numerical tolerance. Report measured values and the first failing feature,
including any message, rather than only pass/fail. FeatureCut3's automatic feature scope
is on unless the step names bodies.

`extents.swb` checks the other end conditions, each feature on its own sketch:

| Feature | Sketch on XY | Expected span | Volume after it (mm³) |
| --- | --- | --- | --- |
| Block, symmetric 10 mm | 20 × 10 mm rectangle centered at the origin | Z −5 to +5 | 2000 |
| Boss, 8 mm plus 7 mm second side | radius 2 at (5, 0) | Z −7 to +8 | 2000 + 20π |
| Hole, through all both ways | radius 1 at (−5, 0) | whole block | 2000 + 10π |
| Notch, through all toward −Z | radius 1 at (0, −3) | Z −5 to 0 | 2000 + 5π |
| Groove, through all toward +Z, 2 mm second side | radius 1 at (0, 3) | Z −2 to +5 | 2000 − 2π |

These rely on assumptions the authors could not check in SolidWorks; report any
mismatch against them:

- End condition values 0 (blind), 1 (through all) and 6 (mid plane).
- A mid-plane end takes the total depth, split evenly about the sketch plane.
- With both directions on, direction 2 runs opposite direction 1, and the cut helper's
  reversal for the positive normal applies to direction 1 only.
- A symmetric through-all cut is written as through all in both directions.

`planes.swb` checks sketches on the other origin planes, with lengths in mm:

| Feature | Sketch | Expected result | Volume after it (mm³) |
| --- | --- | --- | --- |
| Block, 6 mm | XY (Front): rectangle X 0 to 20, Y 0 to 10 | box X 0 to 20, Y 0 to 10, Z 0 to 6 | 1200 |
| Boss, 15 mm | XZ (Top): rectangle X 2 to 6, Z 2 to 5 | prism X 2 to 6, Y 0 to 15, Z 2 to 5; part box Y 0 to 15 | 1260 |
| Notch, cut 5 mm | YZ (Right): rectangle Y 8 to 12, Z 1 to 3 | removes X 0 to 5, Y 8 to 10, Z 1 to 3 | 1240 |

A boss outside Y 0 to 15 or Z 2 to 5 means the Top plane's axes or normal differ from the
assumptions below. A volume of 1260 after the notch means the cut ran toward −X or the
Right plane's axes differ.

These plane assumptions are unverified too:

- A new part's first three reference planes are Front, Top, and Right, in that order; the
  macro picks them by order, not by name.
- On the Top plane, sketch x is model +X and sketch y is model −Z; its normal is +Y.
- On the Right plane, sketch x is model −Z and sketch y is model +Y; its normal is +X. The
  macro writes a point at model (Y, Z) as sketch (−Z, Y).
- `SketchManager` create calls take sketch-space coordinates on every plane.
- Extrusion and cut directions follow the plane normal the same way as on the Front plane.

`revolve.swb` checks revolves, with lengths in mm:

| Feature | Sketch | Expected result | Volume after it (mm³) |
| --- | --- | --- | --- |
| Tube, full turn about model Y | XY (Front): rectangle X 2 to 6, Y 0 to 4 | tube, radius 2 to 6, Y 0 to 4 | 128π |
| Boss, full turn about model Y, joined | YZ (Right): rectangle Y 4 to 7, Z 0 to 3 | disc, radius 3, Y 4 to 7 | 155π |
| Groove, cut, 90° symmetric about its own construction line on model Y | XY (Front): rectangle X 4 to 6, Y 1 to 3, and a construction line (0, 0) to (0, 4) | removes radius 4 to 6, Y 1 to 3, from 45° toward −Z to 45° toward +Z about +X | 145π |

The macro draws each axis as a construction line in its sketch: a model-space axis after
the profile, and a sketch line in place of that line. The Tube and Boss sketches each get
their own copy of the Y axis. A groove centered anywhere but +X means the symmetric angle
was not split evenly about the sketch plane.

These revolve assumptions are unverified too:

- `IFeatureManager::FeatureRevolve2` takes its angles in radians, end condition 0 (blind)
  for one direction and 6 (mid plane) for a symmetric revolve, and a mid-plane angle is
  the total angle.
- The axis is the sketch's construction line, selected with mark 16 next to the selected
  sketch; a construction line serves as the revolve axis like a centerline does.
- The sketch segment object stays valid for selection after the sketch is closed.
- A cut revolve with merge off still removes material from the single body.

## Further steps

| Macro | Expected volume (mm³) | Created features |
| --- | --- | --- |
| `solids.swb` | 800 + 12π + 16π/3 + 3π² ≈ 884.063086 | 8: four sketches, two bosses, two revolved bosses |
| `relations.swb` | 1000 | 2: sketch, boss |
| `ends.swb` | ≈ 765.775286 | 9: five sketches, two bosses, two cuts |
| `turns.swb` | 88π/3 ≈ 92.153385 | 4: two sketches, one revolved boss, one revolved cut |
| `blends.swb` | 1000 − 5(1 − π/4) − 2.5 ≈ 996.426991 | 4: sketch, boss, fillet, chamfer |
| `shell.swb` | 424 | 3: sketch, boss, shell |
| `draft.swb` | 1000 − 125 tan 2° ≈ 995.634904 | 3: sketch, boss, draft |
| `combine.swb` | 800 + 16π ≈ 850.265482 | 5: two sketches, two bosses, combine |
| `holes.swb` | 4000 − 123.75π ≈ 3611.227909 | 9: three sketches, one boss, two cuts, two patterns, mirror |
| `partial.swb` | 800, after importing its STEP file | 2 before the imported body |

Construction planes, 3D sketches, and construction axes the macros add are not counted.
`draft.swb` may measure 1004.365096 if the draft turns the other way; report which.
`partial.swb` stops at a step the writer does not write; put a STEP file of a
20 × 10 × 4 mm box beside it under the name its second comment line gives.

Calls these macros use that our other SolidWorks macros have not run, or whose arguments
the authors could not check, are **unverified**; report any mismatch against them:

- First to settle: `FeatureExtrusion2` and `FeatureCut3`, which every extrusion and cut
  uses. Our other macros have run `FeatureExtrusion3` and `FeatureCut4` instead.
- `IFace2.Normal` as the outward normal that settles which way a sketch-point hole drills,
  and drawing and cutting such a hole the other way (check that a plate pulled up from the
  holes' sketch gets them).
- A reference plane through three 3D sketch points (`InsertRefPlane` with coincident
  constraints), and `ISketch::ModelToSketchTransform` for points on it.
- The relation names passed to `SketchAddConstraints`, dimensions from `AddDimension2`,
  `AddHorizontalDimension2`, and `AddVerticalDimension2`, and global variables and links
  through `IEquationMgr::Add2`, with `mm` and `deg` units.
- Draft flags in `FeatureExtrusion2` and `FeatureCut3`, end condition 4 with the face at
  mark 1, and the reverse direction of a partial `FeatureRevolve2`.
- That one `EditUndo2` takes back one relation, and at most two take back a dimension and
  its value.
- `InsertMultiFaceDraft`, `InsertCombineFeature`, renaming a body, `InsertAxis2`,
  `IRefAxis::GetRefAxisParams`, the flip arguments of the pattern calls, and
  `InsertMirrorFeature` across a made plane.
- `GetCurrentMacroPathName`, `LoadFile4`, `CreateFeatureFromBody3`,
  `InsertDeleteBody2`, `IMassProperty2::SurfaceArea` and `CenterOfMass`, and
  `IBody2::GetExtremePoint`.

## Later step kinds

These macros come from converting synthetic designs, one for each kind; there are no golden
copies. Volumes are SolidCraft's measure, which the macro also compares. Created features
leave out planes, axes, and the template's origin.

| Design | Expected volume (mm³) | Created features |
| --- | --- | --- |
| Construction plane with an outline on it | 640 | 2: sketch, boss |
| Extrusion from a face | 12471.238898 | 4: two sketches, two bosses |
| Ellipse | 1319.468915 | 2: sketch, boss |
| Spline | 1220 | 2: sketch, boss |
| Chamfer with an angle | 11974.019238 | 3: sketch, boss, chamfer |
| Chamfer with two distances | 11950 | 3: sketch, boss, chamfer |
| A radius for each edge | 11957.079633 | 4: sketch, boss, two fillets |
| Straight sweep | 1256.637061 | 3: two sketches, sweep |
| Arc sweep | 888.264396 | 3: two sketches, sweep |
| Loft of circles | 2199.114858 | 3: two sketches, loft |
| Loft of squares | 2352 | 3: two sketches, loft |
| Move | 12000 | 3: sketch, boss, move |
| Turn | 12000 | 3: sketch, boss, move |
| Copy | 24000 | 3: sketch, boss, copy |
| Combine that keeps its tool | 21000 | 6: two sketches, two bosses, copy, combine |
| Mirrored body | 960 | 3: sketch, boss, mirror |
| Patterned body | 3000 | 3: sketch, boss, pattern |
| Pattern along a line | 12226.194671 | 6: three sketches, two bosses, pattern |
| Pattern with a skipped copy | 12226.194671 | 6: two sketches, two bosses, two patterns |
| Split by a plane | 12000 | 9: three sketches, three bosses, copy, two combines |
| Split face | 12000 | 4: two sketches, boss, split line |
| Offset face | 15600 | 4: two sketches, two bosses |
| Intersecting extrusion | 4523.893421 | 5: two sketches, two bosses, combine |
| Thin extrusion | 477.522083 | 3: two sketches, boss |
| Circular coil | 1998.594891 | 4: two sketches, helix, sweep |
| Square coil | 2544.690049 | 4: two sketches, helix, sweep |
| Cosmetic thread | 1570.796327 | 2: sketch, boss |

The split face has seven faces. The split by a plane leaves two bodies.

### Splines and conics

Each span of a spline or a conic is one equation-driven curve, a polynomial (or a ratio of
two) in `t`, so it is the saved curve itself. A spline of several spans is several curves,
and a wall swept from it is several faces where SolidCraft has one; relations on it are left
out. These are unverified, most important first:

- Whether `CreateEquationSpline2` takes these arguments and these expressions from the API,
  with a period as the decimal separator on every computer.
- Whether it reads them in the length unit `IModelDoc2::GetUnits` names first, and whether
  `ISketchSegment::GetLength` answers in meters to within 0.0000001. The macro stops where
  the lengths differ.
- Whether the ends of neighboring curves join into one closed outline.

### To the next face

An extrusion to the next face passes end condition 11 (read as "up to next") with no depth
(unverified). On the first run, confirm the feature SolidWorks makes says "Up To Next" and ends
where the design does; a partial cover of the profile is the case to try first.

### Shaped sweeps and lofts

These are written only where the sketches alone fix the shape:

- A circle swept with a scale, or along one straight rail, on a straight path square to it, is the
  loft to the end circle.
- A polygon swept with a twist on such a path uses `InsertProtrusionSwept3` with twist control 8
  and the angle in radians. The macro looks for the far corner 7 degrees along the twist, and
  builds it the other way if the corner is not there.
- Straight rails lying on the cone between two coaxial circles, and a straight centerline square
  to two parallel sections, change nothing, so the plain loft is written.
- A loft section that is a point gets a sketch of that point, selected as `EXTSKETCHPOINT`.

Everything else about guides, rails, twist, and scale is refused. All of these calls are
unverified.

### Embosses, replaced faces, and thickened surfaces

An emboss whose sketch lies on the flat face it names is a boss or a cut from that face. The macro
reads the face's outward normal from `IFace2::Normal` to choose the way, and checks that the
profile's corners and quadrant points are on the face. A flat face replaced by a parallel plane is
a boss or a cut of its outline, from the same normal. A surface extruded from one line and then
thickened is drawn as the block it makes. Confirm on the first run that `IFace2::Normal` points
out of the body: both features go the wrong way, and are caught only by the measures at the end,
if it does not.

Fillets with two distances are refused.

### Sheet metal, bosses, frame members, and other steps written as plain steps

A rectangular base flange and its flanges are built as plain solids: the base extruded by the
rule's thickness, and each flange as its bend and flat part extruded along the edge. The report
notes that SolidWorks does not see them as sheet metal. A boss is a post and its hole. A straight
frame member is its library section extruded along its line. A combine that offsets an unchanged
box or cylinder uses a larger one in its place. A boundary fill of one box or cylinder cut by
planes is a copy of it with blocks cut away. A parting draft of an unchanged box is two drafted
extrusions. Dogbones are cut at the corners of a rectangular pocket in a box. A vertex chamfer of
an unchanged box cuts its corner, and deleting the face of a box's chamfered edge joins the edge
back. A thin extrusion of one line, centered on it, is a rectangle. A face moved along its normal
is a replaced face. Removed bodies are deleted with `InsertDeleteBody2`.

Anything else these steps are asked to do is refused.

### Construction planes and holes from edges

Midplanes between parallel planes and planes turned about a fixed line are made from their exact
frames. Midplanes between planes that meet, tangent planes, and planes about a line of the model
are refused: their place depends on geometry the design does not record.

A hole placed from straight edges is drilled at its saved center. The macro first measures the
center's distance to each edge's line and stops if one differs. A listed thread is not added, and
the report says so.

### Designs with several components

A SolidCraft design with two or more components, or one placed more than once, makes one macro. Save it in a folder of its own.
It builds each component's steps in a new part, saves the part beside the macro, and puts the
parts in a new assembly at their saved places, fixed. A component placed several times is one part
file. No file is written over: a name that is taken gets a number, up to 100. Joints and the
nesting of components are not carried over.

Each part is compared with its component's finished shape, and its history ends at a step that
cannot be rebuilt, where that shape comes in from STEP. Without finished shapes, every step has to
be rebuilt. The assembly is compared with the design's volume, box, and center of mass. A step
that works on another component's bodies or features is refused, and so are mirrored and scaled
components.

The macro writes one result file for the whole design. It lists the steps of every component, and
gives the volume, area, box, center of mass, bodies, and faces of the placed parts together. If
the macro stops, the steps it did not come to are listed as `not_run`, and there are no measures.

### Questions for the first run

Each of these is unverified. A wrong guess stops the macro, or fails the check after the
step, and the finished shape is brought in.

Try these first, in this order. The sections above say what each call does.

1. `IFace2::Normal` of a flat face points out of its body (embosses and replaced faces).
2. `CreateEquationSpline2` takes a parametric spline from the API, in the document's length unit.
3. End condition 11 of `FeatureExtrusion2` and `FeatureCut3` is "up to next".
4. `InsertProtrusionSwept3` with twist control 8 takes its angle in radians.
5. `SelectByID2` picks a sketch point as `EXTSKETCHPOINT` for a loft to end on, and
   `ICurve::LineParams` gives an edge's point and direction.

The rest:

- For several components: whether `IModelDocExtension::SaveAs` saves a part and an assembly with
  these arguments; whether preference 9 is the default assembly template; whether
  `AddComponent5` takes an open, saved part; whether `SetTransformAndSolve2` moves it after
  `UnfixComponent`, with `CreateTransform`'s numbers read as the part's X, Y, and Z axes and then
  its origin in meters; whether `FixComponent` fixes the selected one; whether
  `CreateMassProperty2` of an assembly covers every component; and whether `LoadFile4` while
  several parts are open leaves the current part usable. The result file also relies on
  `IBody2::GetMassProperties` giving the center of mass first and the area fifth.

- Whether `IFeatureManager::InsertDeleteBody2(False)` deletes the selected body rather than
  keeping it (removed bodies, offset tools, boundary fills, and parting drafts).
- Whether a draft angle on `FeatureExtrusion2` narrows the section going away from the sketch,
  as a parting draft needs.

- Whether `CreateEllipse` takes its center, major end, and minor end in that order.
- Whether a sketch opens on a construction plane, and whether `IFace2.Normal` and
  `GetClosestPointOn` find the face a step starts on.
- Whether `IEdge::GetTwoAdjacentFaces2` and deleting and remaking a chamfer put its first
  distance on the saved face, and whether reading the finished STEP file for that leaves the
  part active.
- Which call builds a variable fillet. Every shape of `FeatureFillet3` with a radius for
  each end that our other macros tried returned no feature, so the step is refused.
- Whether `LoadFile4` and `CreateFeatureFromBody3` bring an imported body into the part, and
  whether the steps after it then work on that body.
- Whether `InsertScale` with type 1 scales the selected body about the part's origin, and
  what it names the body.
- Whether a sweep of two concentric circles makes a tube.
- Whether `InsertCombineFeature` leaves a wedge as the common volume of its two prisms.
- Whether a loft joins the corners of two squares as the design does. Our other macros have
  run `InsertProtrusionSwept3` and `InsertProtrusionBlend2`, with merge on only.
- The argument order of `InsertMoveCopyBody2`, the order of its three angles, and whether it
  makes a copy moved by nothing.
- Whether `InsertMirrorFeature` and the pattern calls take whole bodies with mark 256.
- Whether `InsertCombineFeature` for the common volume takes every body in one list, and
  whether a combined body can be renamed through its feature's faces.
- Whether `InsertSplitLineProject` splits the face with the sketch at mark 4 and the face at
  mark 1.
- Whether `SketchUseEdge3` of a selected face outlines all of it, and whether a sketch on a
  face looks out of the part: a face moved out is a boss that way, and one moved in is a cut
  reversed.
- Where `InsertHelix` starts, and which hand it winds with `Clockwise` off.
- Whether a face can be deleted and the gap healed through the API. We know no call for it,
  so only a box's chamfered edge is put back.

### Several bodies and domes

Each of these is unverified too:

- Whether a body selected with mark 8 and automatic selection off limits `FeatureCut3`,
  `FeatureExtrusion2`, `FeatureRevolve2`, `InsertProtrusionSwept3`, and
  `InsertProtrusionBlend2` to it. Our other macros have done this with `FeatureCut4` only.
- What SolidWorks names a body after a join, a cut, or a face treatment changes it, and
  whether `IBody2.Name` can be set back.
- Whether `IBody2.GetMassProperties(1#)` gives the volume at index 3 for each body.
- Whether `LoadFile4` opens a STEP file of several solids as one part with several bodies.
  If it opens an assembly, the last comparison says the bodies' volumes could not be
  compared.
- Whether `ISketchManager::CreateEllipticalArc` takes the center, both axis ends, start,
  end, and direction, and which direction value draws the short arc.
- Whether `ICurve.IsCircle` and `CircleParams` describe a round face's edges, and whether a
  revolve limited to one body draws a dome on it. A half ellipse dome of height h on radius r
  adds 2πr²h/3; a spherical one adds πh(3r² + h²)/6.
