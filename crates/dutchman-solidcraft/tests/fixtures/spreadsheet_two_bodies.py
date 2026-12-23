# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --env=QT_QPA_PLATFORM=offscreen --command=FreeCADCmd org.freecad.FreeCAD spreadsheet_two_bodies.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
#
# Two 20 x 10 x 10 mm blocks, in two bodies, whose width and height come from one spreadsheet.
# The bodies of the first document are outside any App::Part. Each body of the second is in an
# App::Part, and the second sketch takes its height from the first body's sketch.
import os
import FreeCAD as App
import Part
import Sketcher

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)


def block(doc, left, sheet=True):
    body = doc.addObject("PartDesign::Body", "Block")
    sketch = body.newObject("Sketcher::SketchObject", "Outline")
    corners = [
        App.Vector(left, 0),
        App.Vector(left + 20, 0),
        App.Vector(left + 20, 10),
        App.Vector(left, 10),
    ]
    for index in range(4):
        sketch.addGeometry(Part.LineSegment(corners[index], corners[(index + 1) % 4]), False)
    for index in range(4):
        sketch.addConstraint(Sketcher.Constraint("Coincident", index, 2, (index + 1) % 4, 1))
    for index, kind in enumerate(["Horizontal", "Vertical", "Horizontal", "Vertical"]):
        sketch.addConstraint(Sketcher.Constraint(kind, index))
    if left:
        sketch.addConstraint(Sketcher.Constraint("PointOnObject", 0, 1, -1))
        sketch.addConstraint(Sketcher.Constraint("DistanceX", -1, 1, 0, 1, left))
    else:
        sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -1, 1))
    across = sketch.addConstraint(Sketcher.Constraint("DistanceX", 0, 1, 0, 2, 20))
    sketch.renameConstraint(across, "across")
    up = sketch.addConstraint(Sketcher.Constraint("DistanceY", 1, 1, 1, 2, 10))
    sketch.renameConstraint(up, "up")
    if sheet:
        sketch.setExpression(".Constraints.across", "Sizes.Width")
    pad = body.newObject("PartDesign::Pad", "Raise")
    pad.Profile = sketch
    pad.Length = 10
    if sheet:
        pad.setExpression("Length", "Sizes.Height")
    return body, sketch


def spreadsheet(doc):
    sheet = doc.addObject("Spreadsheet::Sheet", "Sizes")
    for address, content, alias in [("A1", "=20 mm", "Width"), ("A2", "=10 mm", "Height")]:
        sheet.set(address, content)
        sheet.setAlias(address, alias)
    doc.recompute()


doc = App.newDocument("LooseBlocks")
spreadsheet(doc)
bodies = [block(doc, left)[0] for left in (0, 30)]
doc.recompute()
for body in bodies:
    assert abs(body.Shape.Volume - 2000) < 1e-6, body.Shape.Volume
doc.saveAs(os.path.join(out, "spreadsheet_loose_bodies.FCStd"))

doc = App.newDocument("SharedSheet")
spreadsheet(doc)
# A cell nothing reads.
sheet = doc.getObject("Sizes")
sheet.set("A3", "=7 mm")
sheet.setAlias("A3", "Spare")
doc.recompute()
bodies, sketches = [], []
for left in (0, 30):
    body, sketch = block(doc, left)
    holder = doc.addObject("App::Part", "Holder")
    holder.addObject(body)
    bodies.append(body)
    sketches.append(sketch)
sketches[1].setExpression(".Constraints.up", "Outline.Constraints.up")
for width, up, height in [(24, 12, 15), (20, 10, 10)]:
    sheet = doc.getObject("Sizes")
    sheet.set("A1", "=%d mm" % width)
    sheet.set("A2", "=%d mm" % height)
    sketches[0].setDatum("up", App.Units.Quantity("%d mm" % up))
    doc.recompute()
    for body in bodies:
        assert abs(body.Shape.Volume - width * up * height) < 1e-6, body.Shape.Volume
        print(body.Name, width, up, height, body.Shape.Volume)
doc.saveAs(os.path.join(out, "spreadsheet_two_parts.FCStd"))

# The same two parts with the second height read from the first sketch, and no spreadsheet.
doc = App.newDocument("LinkedBlocks")
sketches = []
for left in (0, 30):
    body, sketch = block(doc, left, sheet=False)
    doc.addObject("App::Part", "Holder").addObject(body)
    sketches.append(sketch)
sketches[1].setExpression(".Constraints.up", "Outline.Constraints.up")
for up in (12, 10):
    sketches[0].setDatum("up", App.Units.Quantity("%d mm" % up))
    doc.recompute()
    for body in [o for o in doc.Objects if o.TypeId == "PartDesign::Body"]:
        assert abs(body.Shape.Volume - 20 * up * 10) < 1e-6, body.Shape.Volume
        print(body.Name, up, body.Shape.Volume)
doc.saveAs(os.path.join(out, "linked_two_parts.FCStd"))
