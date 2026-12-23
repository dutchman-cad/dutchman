# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --command=FreeCADCmd org.freecad.FreeCAD carbon-copy.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
#
# Each document pads a plate from its own sketch, then builds one pad and one pocket from
# sketches that are carbon copies of two other sketches, Boss and Slot.
import os
from math import pi

import FreeCAD as App
import Part
from Sketcher import Constraint

OUT = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(OUT, exist_ok=True)
V = App.Vector


def attach(body, name, plane, offset=0.0):
    """A sketch on one of the body's origin planes, moved along its normal."""
    sketch = body.newObject("Sketcher::SketchObject", name)
    feature = next(f for f in body.Origin.OriginFeatures if f.Role == plane)
    sketch.AttachmentSupport = [(feature, "")]
    sketch.MapMode = "FlatFace"
    sketch.AttachmentOffset = App.Placement(V(0, 0, offset), App.Rotation())
    return sketch


def rectangle(sketch, x, y, width, height, sides=4):
    """A dimensioned rectangle whose width and height are named; three sides leave it open."""
    at = [V(x, y, 0), V(x + width, y, 0), V(x + width, y + height, 0), V(x, y + height, 0)]
    lines = [Part.LineSegment(at[i], at[(i + 1) % 4]) for i in range(sides)]
    first = sketch.addGeometry(lines, False)[0]
    for i in range(sides):
        if i + 1 < sides:
            sketch.addConstraint(Constraint("Coincident", first + i, 2, first + i + 1, 1))
        sketch.addConstraint(Constraint("Horizontal" if i % 2 == 0 else "Vertical", first + i))
    if sides == 4:
        sketch.addConstraint(Constraint("Coincident", first + 3, 2, first, 1))
    named = [
        ("Width", Constraint("DistanceX", first, 1, first, 2, width)),
        ("Height", Constraint("DistanceY", first + 1, 1, first + 1, 2, height)),
    ]
    if sides < 4:
        sketch.addConstraint(Constraint("Equal", first, first + 2))
    for name, constraint in named:
        sketch.renameConstraint(sketch.addConstraint(constraint), name)
    # Left unnamed on purpose: their expressions name them by position.
    sketch.addConstraint(Constraint("DistanceX", -1, 1, first, 1, x))
    sketch.addConstraint(Constraint("DistanceY", -1, 1, first, 1, y))


def copied(body, name, source, plane, offset, construction):
    sketch = attach(body, name, plane, offset)
    body.Document.recompute()
    sketch.setAllowUnaligned(True)
    sketch.carbonCopy(source.Name, construction)
    return sketch


def close(sketch):
    """The copy's own fourth side."""
    line = sketch.addGeometry(Part.LineSegment(sketch.getPoint(2, 2), sketch.getPoint(0, 1)), False)
    sketch.addConstraint(Constraint("Coincident", line, 1, 2, 2))
    sketch.addConstraint(Constraint("Coincident", line, 2, 0, 1))


def disk(sketch, radius):
    """The copy's own circle, centered on a corner of the copied construction lines."""
    circle = sketch.addGeometry(Part.Circle(sketch.getPoint(0, 1), V(0, 0, 1), radius), False)
    sketch.addConstraint(Constraint("Coincident", circle, 3, 0, 1))
    sketch.addConstraint(Constraint("Radius", circle, radius))


def extrude(body, kind, name, sketch, length):
    feature = body.newObject("PartDesign::" + kind, name)
    feature.Profile = sketch
    feature.Length = length
    sketch.Visibility = False
    body.Document.recompute()
    return feature


def document(name, volume, boss_at=("XY_Plane", 30), slot_at=("XY_Plane", 35), construction=False, sides=4, finish=None, placed=False):
    doc = App.newDocument(name)
    body = doc.addObject("PartDesign::Body", "Body")
    plate = attach(body, "Plate", "XY_Plane")
    rectangle(plate, 0, 0, 60, 40)
    boss = attach(body, "Boss", "XY_Plane")
    rectangle(boss, 8, 6, 20, 12, sides)
    slot = attach(body, "Slot", "XY_Plane")
    rectangle(slot, 12, 7, 10, 5, sides)
    doc.recompute()
    boss_copy = copied(body, "BossCopy", boss, *boss_at, construction)
    slot_copy = copied(body, "SlotCopy", slot, *slot_at, construction)
    if finish:
        finish(boss_copy, 6)
        finish(slot_copy, 1.5)
    doc.recompute()
    extrude(body, "Pad", "PlatePad", plate, 30)
    extrude(body, "Pad", "CopyPad", boss_copy, 5)
    extrude(body, "Pocket", "CopyPocket", slot_copy, 4)
    for sketch in (plate, boss, slot, boss_copy, slot_copy):
        if not sketch.isValid() or not sketch.FullyConstrained:
            raise RuntimeError(f"{name}: {sketch.Name} is not solved and fully constrained")
    if len(boss_copy.ExpressionEngine) != 4 or len(slot_copy.ExpressionEngine) != 4:
        raise RuntimeError(f"{name}: the copies do not follow their sources")
    if abs(body.Shape.Volume - volume) > 1e-6:
        raise RuntimeError(f"{name}: unexpected volume {body.Shape.Volume}")
    if placed:
        # An App::Part that a link places a second time makes the document an assembly.
        part = doc.addObject("App::Part", "Part")
        part.addObject(body)
        doc.recompute()
        link = doc.addObject("App::Link", "Copy")
        link.LinkedObject = part
        link.Placement = App.Placement(V(100, 0, 0), App.Rotation())
        doc.recompute()
    doc.saveAs(os.path.join(OUT, name + ".FCStd"))
    App.closeDocument(doc.Name)


PLATE = 60 * 40 * 30
RECTANGLES = PLATE + 20 * 12 * 5 - 10 * 5 * 4
document("parallel", RECTANGLES)
document("rotated", RECTANGLES, boss_at=("XZ_Plane", 0), slot_at=("YZ_Plane", 60))
document("construction", PLATE + pi * 6**2 * 5 - pi * 1.5**2 * 4, construction=True, finish=disk)
document("closed", RECTANGLES, sides=3, finish=lambda sketch, _: close(sketch))
document("placed", RECTANGLES, placed=True)
