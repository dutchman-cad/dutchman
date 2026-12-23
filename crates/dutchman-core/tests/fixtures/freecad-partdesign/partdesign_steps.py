# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Run: DUTCHMAN_FIXTURE_OUT=/path flatpak run --env=QT_QPA_PLATFORM=offscreen \
#      --filesystem=/path --command=FreeCADCmd org.freecad.FreeCAD partdesign_steps.py
# Every document is a 40 x 30 x 10 mm plate, one PartDesign step, and one round pocket after it.
# DUTCHMAN_FIXTURE_ONLY=name,name makes only those documents. Each prints its volume.
import os
import FreeCAD as App
import Part
import Sketcher

V = App.Vector
out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)
only = os.environ.get("DUTCHMAN_FIXTURE_ONLY")


def place(sketch, origin, axis=None, degrees=0.0):
    rotation = App.Rotation(axis, degrees) if axis else App.Rotation()
    sketch.Placement = App.Placement(V(*origin), rotation)


def sketch(body, name, origin=(0, 0, 0), axis=None, degrees=0.0):
    s = body.newObject("Sketcher::SketchObject", name)
    place(s, origin, axis, degrees)
    return s


def rectangle(s, x0, y0, x1, y1):
    points = [V(x0, y0, 0), V(x1, y0, 0), V(x1, y1, 0), V(x0, y1, 0)]
    first = s.GeometryCount
    for i in range(4):
        s.addGeometry(Part.LineSegment(points[i], points[(i + 1) % 4]), False)
    for i in range(4):
        s.addConstraint(Sketcher.Constraint("Coincident", first + i, 2, first + (i + 1) % 4, 1))
    return s


def circle(s, x, y, r):
    s.addGeometry(Part.Circle(V(x, y, 0), V(0, 0, 1), r), False)
    return s


def feature(body, kind, name, profile=None, **values):
    f = body.newObject("PartDesign::" + kind, name)
    if profile is not None:
        f.Profile = profile
    for key, value in values.items():
        setattr(f, key, value)
    return f


def face(shape_owner, x=None, y=None, z=None):
    """The name of the flat face whose center is at the given coordinates."""
    found = []
    for i, f in enumerate(shape_owner.Shape.Faces, 1):
        c = f.CenterOfMass
        if all(w is None or abs(w - v) < 1e-6 for w, v in zip((x, y, z), (c.x, c.y, c.z))):
            found.append("Face%d" % i)
    if len(found) != 1:
        raise RuntimeError("%s: %d faces at %r" % (shape_owner.Name, len(found), (x, y, z)))
    return found[0]


def step(name):
    def wrap(build):
        if only and name not in only.split(","):
            return build
        doc = App.newDocument(name)
        doc.License = "CC0 1.0 Universal"
        doc.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"
        body = doc.addObject("PartDesign::Body", "Body")
        base = rectangle(sketch(body, "BaseSketch"), 0, 0, 40, 30)
        plate = feature(body, "Pad", "Plate", base, Length=10)
        doc.recompute()
        build(doc, body, plate)
        doc.recompute()
        before = body.Shape.Volume
        hole = circle(sketch(body, "HoleSketch", (0, 0, 10)), 4, 26, 2)
        feature(body, "Pocket", "Hole", hole, Length=5)
        doc.recompute()
        bad = [o.Name for o in doc.Objects if not o.isValid() or "Invalid" in o.State]
        if bad or not body.Shape.isValid():
            print("FAILED", name, bad)
            raise RuntimeError(name)
        if abs(before - body.Shape.Volume) < 1.0:
            raise RuntimeError(name + ": the last pocket removed nothing")
        doc.saveAs(os.path.join(out, name + ".FCStd"))
        center = body.Shape.Solids[0].CenterOfMass
        print("%-28s %.6f solids %d center %.6f %.6f %.6f"
              % (name, body.Shape.Volume, len(body.Shape.Solids), center.x, center.y, center.z))
        App.closeDocument(doc.Name)
        return build
    return wrap


# Pads and pockets: how far they go and in which direction.
def tower(doc, body):
    """A block on the plate's right end, so a sideways or upward limit has a face to meet."""
    s = rectangle(sketch(body, "TowerSketch", (0, 0, 10)), 30, 0, 40, 30)
    f = feature(body, "Pad", "Tower", s, Length=20)
    doc.recompute()
    return f


SIDE = (V(0, 1, 0), 90)  # a sketch plane whose normal is +X


@step("pad_up_to_face")
def _(doc, body, plate):
    t = tower(doc, body)
    s = circle(sketch(body, "BarSketch", (5, 0, 0), *SIDE), -20, 15, 3)
    feature(body, "Pad", "Bar", s, Type="UpToFace", UpToFace=(t, [face(t, x=30, z=20)]))


@step("pad_up_to_face_offset")
def _(doc, body, plate):
    t = tower(doc, body)
    s = circle(sketch(body, "BarSketch", (5, 0, 0), *SIDE), -10, 15, 3)
    feature(body, "Pad", "Bar", s, Type="UpToFace", UpToFace=(t, [face(t, x=30, z=20)]), Offset=-2)


@step("pad_up_to_datum")
def _(doc, body, plate):
    d = body.newObject("PartDesign::Plane", "Stop")
    d.Placement = App.Placement(V(0, 0, 18), App.Rotation())
    doc.recompute()
    s = circle(sketch(body, "BossSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pad", "Boss", s, Type="UpToFace", UpToFace=(d, [""]))


@step("pad_up_to_first")
def _(doc, body, plate):
    tower(doc, body)
    s = circle(sketch(body, "BarSketch", (5, 0, 0), *SIDE), -20, 15, 3)
    feature(body, "Pad", "Bar", s, Type="UpToFirst")


@step("pad_up_to_last")
def _(doc, body, plate):
    tower(doc, body)
    s = circle(sketch(body, "BarSketch", (5, 0, 0), *SIDE), -20, 15, 3)
    feature(body, "Pad", "Bar", s, Type="UpToLast")


# FreeCAD applies an offset to these ends too, but the reader does not state it.
def pad_offset(name, offset, **values):
    @step(name)
    def _(doc, body, plate):
        t = tower(doc, body)
        s = circle(sketch(body, "BarSketch", (5, 0, 0), *SIDE), -20, 15, 3)
        if values["Type"] == "UpToShape":
            values["UpToShape"] = [(t, [face(t, x=30, z=20)])]
        feature(body, "Pad", "Bar", s, Offset=offset, **values)


pad_offset("pad_up_to_first_offset", -2, Type="UpToFirst")
pad_offset("pad_up_to_last_offset", 2, Type="UpToLast")
pad_offset("pad_up_to_shape_offset", -2, Type="UpToShape")


@step("pad_two_sides")
def _(doc, body, plate):
    s = circle(sketch(body, "BossSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pad", "Boss", s, SideType="Two sides", Length=8, Length2=14)


@step("pad_symmetric")
def _(doc, body, plate):
    s = circle(sketch(body, "BossSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pad", "Boss", s, SideType="Symmetric", Length=30)


@step("pad_custom_direction")
def _(doc, body, plate):
    s = circle(sketch(body, "BossSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pad", "Boss", s, Length=8, UseCustomVector=True, Direction=V(0, 0, 1))


@step("pad_custom_reversed")
def _(doc, body, plate):
    s = circle(sketch(body, "BossSketch"), 20, 15, 5)
    feature(body, "Pad", "Boss", s, Length=8, UseCustomVector=True, Direction=V(0, 0, -1))


@step("pad_custom_slanted")
def _(doc, body, plate):
    s = circle(sketch(body, "BossSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pad", "Boss", s, Length=8, UseCustomVector=True, Direction=V(0.5, 0, 1))


@step("pocket_through_all")
def _(doc, body, plate):
    s = circle(sketch(body, "CutSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pocket", "Cut", s, Type="ThroughAll")


@step("pocket_through_all_symmetric")
def _(doc, body, plate):
    s = circle(sketch(body, "CutSketch", (0, 0, 5)), 20, 15, 5)
    feature(body, "Pocket", "Cut", s, Type="ThroughAll", SideType="Symmetric")


@step("pocket_up_to_first")
def _(doc, body, plate):
    s = circle(sketch(body, "CutSketch", (0, 0, 4)), 20, 15, 5)
    feature(body, "Pocket", "Cut", s, Type="UpToFirst")


@step("pocket_up_to_face")
def _(doc, body, plate):
    s = rectangle(sketch(body, "LedgeSketch", (0, 0, 10)), 20, 0, 40, 10)
    ledge = feature(body, "Pocket", "Ledge", s, Length=6)
    doc.recompute()
    s = circle(sketch(body, "CutSketch", (0, 0, 10)), 12, 18, 5)
    feature(body, "Pocket", "Cut", s, Type="UpToFace", UpToFace=(ledge, [face(ledge, x=30, y=5, z=4)]))


@step("pocket_two_sides")
def _(doc, body, plate):
    s = circle(sketch(body, "CutSketch", (0, 0, 6)), 20, 15, 5)
    feature(body, "Pocket", "Cut", s, SideType="Two sides", Length=3, Length2=9)


@step("pocket_custom_direction")
def _(doc, body, plate):
    s = circle(sketch(body, "CutSketch", (0, 0, 10)), 20, 15, 5)
    feature(body, "Pocket", "Cut", s, Length=4, UseCustomVector=True, Direction=V(0, 0, -1))


# Turned, swept, lofted, and coiled steps.
@step("groove")
def _(doc, body, plate):
    s = rectangle(sketch(body, "GrooveSketch", (20, 15, 0), V(1, 0, 0), 90), 4, 6, 8, 12)
    feature(body, "Groove", "Groove", s, ReferenceAxis=(s, ["V_Axis"]), Angle=360)


@step("groove_partial")
def _(doc, body, plate):
    s = rectangle(sketch(body, "GrooveSketch", (20, 15, 0), V(1, 0, 0), 90), 4, 6, 8, 12)
    feature(body, "Groove", "Groove", s, ReferenceAxis=(s, ["V_Axis"]), Angle=120)


@step("groove_symmetric")
def _(doc, body, plate):
    s = rectangle(sketch(body, "GrooveSketch", (20, 15, 0), V(1, 0, 0), 90), 4, 6, 8, 12)
    feature(body, "Groove", "Groove", s, ReferenceAxis=(s, ["V_Axis"]), Angle=120, SideType="Symmetric")


@step("groove_through_all")
def _(doc, body, plate):
    s = rectangle(sketch(body, "GrooveSketch", (20, 15, 0), V(1, 0, 0), 90), 4, 6, 8, 12)
    feature(body, "Groove", "Groove", s, ReferenceAxis=(s, ["V_Axis"]), Type="ThroughAll")


def bent(body, name, z):
    s = sketch(body, name, (0, 0, z))
    s.addGeometry(Part.LineSegment(V(-2, 8, 0), V(20, 8, 0)), False)
    s.addGeometry(Part.ArcOfCircle(Part.Circle(V(20, 14, 0), V(0, 0, 1), 6), -1.5707963267948966, 0), False)
    s.addGeometry(Part.LineSegment(V(26, 14, 0), V(26, 32, 0)), False)
    s.addConstraint(Sketcher.Constraint("Tangent", 0, 2, 1, 1))
    s.addConstraint(Sketcher.Constraint("Tangent", 1, 2, 2, 1))
    return s


@step("additive_pipe")
def _(doc, body, plate):
    path = bent(body, "PathSketch", 10)
    s = circle(sketch(body, "RodSketch", (-2, 0, 0), *SIDE), -10, 8, 2)
    feature(body, "AdditivePipe", "Rod", s, Spine=path)


@step("subtractive_pipe")
def _(doc, body, plate):
    path = bent(body, "PathSketch", 10)
    s = circle(sketch(body, "RodSketch", (-2, 0, 0), *SIDE), -10, 8, 2)
    feature(body, "SubtractivePipe", "Channel", s, Spine=path)


@step("subtractive_pipe_edges")
def _(doc, body, plate):
    path = bent(body, "PathSketch", 10)
    s = circle(sketch(body, "RodSketch", (-2, 0, 0), *SIDE), -10, 8, 2)
    feature(body, "SubtractivePipe", "Channel", s, Spine=(path, ["Edge1", "Edge2", "Edge3"]))


@step("subtractive_loft")
def _(doc, body, plate):
    low = rectangle(sketch(body, "LowSketch", (0, 0, 2)), 15, 12, 25, 18)
    top = rectangle(sketch(body, "TopSketch", (0, 0, 10)), 12, 9, 28, 21)
    feature(body, "SubtractiveLoft", "Funnel", top, Sections=[low])


@step("subtractive_loft_ruled")
def _(doc, body, plate):
    low = rectangle(sketch(body, "LowSketch", (0, 0, 2)), 15, 12, 25, 18)
    mid = rectangle(sketch(body, "MidSketch", (0, 0, 6)), 16, 13, 24, 17)
    top = rectangle(sketch(body, "TopSketch", (0, 0, 10)), 12, 9, 28, 21)
    feature(body, "SubtractiveLoft", "Funnel", top, Sections=[mid, low], Ruled=True)


def coil(body, name, r):
    s = sketch(body, name, (20, 15, 0), V(1, 0, 0), 90)
    return circle(s, r, 12, 0.8)


@step("additive_helix")
def _(doc, body, plate):
    post = circle(sketch(body, "PostSketch", (0, 0, 10)), 20, 15, 6)
    feature(body, "Pad", "Post", post, Length=20)
    s = sketch(body, "WireSketch", (20, 15, 0), V(1, 0, 0), 90)
    rectangle(s, 5, 12, 7, 13)
    feature(body, "AdditiveHelix", "Rib", s, ReferenceAxis=(s, ["V_Axis"]), Mode="pitch-height-angle", Pitch=4, Height=12)


@step("subtractive_helix")
def _(doc, body, plate):
    post = circle(sketch(body, "PostSketch", (0, 0, 10)), 20, 15, 6)
    feature(body, "Pad", "Post", post, Length=20)
    s = coil(body, "WireSketch", 6)
    feature(body, "SubtractiveHelix", "Thread", s, ReferenceAxis=(s, ["V_Axis"]), Mode="pitch-turns-angle", Pitch=4, Turns=3)


# Drafts.
@step("draft_face")
def _(doc, body, plate):
    feature(body, "Draft", "Taper", Base=(plate, [face(plate, x=40)]),
            NeutralPlane=(plate, [face(plate, z=0)]), Angle=5)


@step("draft_two_faces_reversed")
def _(doc, body, plate):
    feature(body, "Draft", "Taper", Base=(plate, [face(plate, x=40), face(plate, x=0)]),
            NeutralPlane=(plate, [face(plate, z=0)]), Angle=5, Reversed=True)


@step("draft_from_top")
def _(doc, body, plate):
    feature(body, "Draft", "Taper", Base=(plate, [face(plate, x=40)]),
            NeutralPlane=(plate, [face(plate, z=10)]), Angle=5)


@step("draft_from_side")
def _(doc, body, plate):
    feature(body, "Draft", "Taper", Base=(plate, [face(plate, x=40)]),
            NeutralPlane=(plate, [face(plate, y=0)]), Angle=5)


@step("draft_from_far_side")
def _(doc, body, plate):
    feature(body, "Draft", "Taper", Base=(plate, [face(plate, x=40)]),
            NeutralPlane=(plate, [face(plate, y=30)]), Angle=5)


@step("draft_from_ledge")
def _(doc, body, plate):
    s = rectangle(sketch(body, "LedgeSketch", (0, 0, 10)), 20, 0, 40, 10)
    ledge = feature(body, "Pocket", "Ledge", s, Length=6)
    doc.recompute()
    feature(body, "Draft", "Taper", Base=(ledge, [face(ledge, x=0)]),
            NeutralPlane=(ledge, [face(ledge, x=30, y=5, z=4)]), Angle=5)


@step("draft_datum")
def _(doc, body, plate):
    d = body.newObject("PartDesign::Plane", "Neutral")
    d.Placement = App.Placement(V(0, 0, 4), App.Rotation())
    doc.recompute()
    feature(body, "Draft", "Taper", Base=(plate, [face(plate, x=40)]), NeutralPlane=(d, [""]), Angle=5)


# Primitives.
SOLIDS = {
    "box": ("Box", dict(Length=8, Width=6, Height=4)),
    "cylinder": ("Cylinder", dict(Radius=4, Height=4, Angle=360)),
    "cylinder_part": ("Cylinder", dict(Radius=4, Height=4, Angle=120)),
    "cone": ("Cone", dict(Radius1=4, Radius2=2, Height=4, Angle=360)),
    "sphere": ("Sphere", dict(Radius=4, Angle1=-90, Angle2=90, Angle3=360)),
    "torus": ("Torus", dict(Radius1=6, Radius2=2, Angle1=-180, Angle2=180, Angle3=360)),
    "ellipsoid": ("Ellipsoid", dict(Radius1=3, Radius2=5, Radius3=4, Angle1=-90, Angle2=90, Angle3=360)),
    "cone_part": ("Cone", dict(Radius1=4, Radius2=2, Height=4, Angle=120)),
    "sphere_part": ("Sphere", dict(Radius=4, Angle1=-30, Angle2=60, Angle3=120)),
    "torus_part": ("Torus", dict(Radius1=6, Radius2=2, Angle1=-180, Angle2=180, Angle3=120)),
    "torus_open": ("Torus", dict(Radius1=6, Radius2=2, Angle1=-60, Angle2=135, Angle3=360)),
    "ellipsoid_round": ("Ellipsoid", dict(Radius1=3, Radius2=5, Radius3=0, Angle1=-90, Angle2=90, Angle3=360)),
    "ellipsoid_part": ("Ellipsoid", dict(Radius1=3, Radius2=5, Radius3=5, Angle1=-30, Angle2=60, Angle3=120)),
    "cylinder_skewed": ("Cylinder", dict(Radius=4, Height=4, Angle=360, FirstAngle=20, SecondAngle=10)),
    "prism_skewed": ("Prism", dict(Polygon=6, Circumradius=4, Height=4, FirstAngle=20, SecondAngle=10)),
    "prism": ("Prism", dict(Polygon=6, Circumradius=4, Height=4)),
    "wedge": ("Wedge", dict(Xmin=0, Ymin=0, Zmin=0, X2min=2, Z2min=2, Xmax=8, Ymax=4, Zmax=8, X2max=6, Z2max=6)),
}


def primitive(name, effect):
    kind, sizes = SOLIDS[name]

    @step("%s_%s" % (effect.lower(), name))
    def _(doc, body, plate):
        f = feature(body, effect + kind, "Solid", **sizes)
        z = 10 if name.startswith("torus") else 8 if effect == "Additive" else 7
        f.Placement = App.Placement(V(20, 15, z), App.Rotation(V(0, 0, 1), 30))


for solid in SOLIDS:
    for effect in ("Additive", "Subtractive"):
        primitive(solid, effect)


# Booleans of two Bodies.
def boolean(name, kind, hidden=False):
    @step(name)
    def _(doc, body, plate):
        tool = doc.addObject("PartDesign::Body", "ToolBody")
        s = rectangle(sketch(tool, "ToolSketch", (0, 0, 4)), 10, -5, 30, 35 if kind == "Cut" else 20)
        feature(tool, "Pad", "ToolPad", s, Length=12)
        doc.recompute()
        f = body.newObject("PartDesign::Boolean", "Combine")
        f.Type = kind
        f.setObjects([tool])
        # The window's Boolean command hides the Body it uses.
        tool.Visibility = not hidden


boolean("boolean_fuse", "Fuse")
boolean("boolean_cut", "Cut")
boolean("boolean_cut_hidden", "Cut", hidden=True)


@step("boolean_chain_hidden")
def _(doc, body, plate):
    # The Body cuts a second Body, from which a third one has cut a notch.
    tool = doc.addObject("PartDesign::Body", "ToolBody")
    s = rectangle(sketch(tool, "ToolSketch", (0, 0, 4)), 10, -5, 30, 35)
    feature(tool, "Pad", "ToolPad", s, Length=12)
    inner = doc.addObject("PartDesign::Body", "InnerBody")
    s = rectangle(sketch(inner, "InnerSketch", (0, 0, 4)), 16, -10, 24, 10)
    feature(inner, "Pad", "InnerPad", s, Length=12)
    doc.recompute()
    f = tool.newObject("PartDesign::Boolean", "InnerCombine")
    f.Type = "Cut"
    f.setObjects([inner])
    doc.recompute()
    f = body.newObject("PartDesign::Boolean", "Combine")
    f.Type = "Cut"
    f.setObjects([tool])
    tool.Visibility = False
    inner.Visibility = False


@step("boolean_common")
def _(doc, body, plate):
    tool = doc.addObject("PartDesign::Body", "ToolBody")
    s = rectangle(sketch(tool, "ToolSketch", (0, 0, 4)), -5, 5, 30, 35)
    feature(tool, "Pad", "ToolPad", s, Length=12)
    doc.recompute()
    f = body.newObject("PartDesign::Boolean", "Combine")
    f.Type = "Common"
    f.setObjects([tool])
