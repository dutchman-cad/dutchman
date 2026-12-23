# Synthetic fixture, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --env=QT_QPA_PLATFORM=offscreen --command=FreeCADCmd org.freecad.FreeCAD spreadsheet_drives.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
#
# A plate whose sizes all come from a spreadsheet: aliases, references between cells, units
# (millimeters, inches, degrees, and none), a reference to another sketch's constraint, and
# functions SolidCraft lacks. The script changes each driving cell and prints the volume
# FreeCAD then gives; the tests expect the same from SolidCraft.
import os
import FreeCAD as App
import Part
import Sketcher

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)
doc = App.newDocument("SpreadsheetDrives")
body = doc.addObject("PartDesign::Body", "Body")
sheet = doc.addObject("Spreadsheet::Sheet", "Sizes")
cells = [
    ("A1", "Plate", None),
    ("B1", "=60 mm", "Width"),
    ("B2", "=Width * 2 / 3", "Depth"),
    ("B3", "=0.5 in", "Thick"),
    ("B4", "=6 mm", "Bore"),
    ("B5", "=3", "Count"),
    ("B6", "=(Width - 2 * Margin) / (Count - 1)", "Pitch"),
    ("B7", "=10 mm", "Margin"),
    ("B8", "=30 deg", "Lean"),
    ("B9", "=Thick - 2.7 mm", "Drill"),
    ("B10", "=Width * Depth", "Area"),
    ("B11", "=cbrt(64)", "Root"),
    ("B12", "=Count > 2 ? 8 mm : 4 mm", "Slot"),
    ("B13", "=2.7 kg", "Weight"),
    ("C1", "=Depth / 2", None),
]
for address, content, alias in cells:
    sheet.set(address, content)
    if alias:
        sheet.setAlias(address, alias)
doc.recompute()


def origin(role):
    return next(o for o in body.Origin.OriginFeatures if o.Role == role)


def rectangle(sketch, width, height):
    a, b, c, d = (App.Vector(*p) for p in [(0, 0), (width, 0), (width, height), (0, height)])
    for p, q in [(a, b), (b, c), (c, d), (d, a)]:
        sketch.addGeometry(Part.LineSegment(p, q), False)
    for i in range(4):
        sketch.addConstraint(Sketcher.Constraint("Coincident", i, 2, (i + 1) % 4, 1))
    for i, kind in enumerate(["Horizontal", "Vertical", "Horizontal", "Vertical"]):
        sketch.addConstraint(Sketcher.Constraint(kind, i))
    sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -1, 1))


outline = body.newObject("Sketcher::SketchObject", "Outline")
outline.AttachmentSupport = [(origin("XY_Plane"), "")]
outline.MapMode = "FlatFace"
rectangle(outline, 60, 40)
for name, args, expression in [
    ("Length", ("DistanceX", 0, 1, 0, 2, 60), "Sizes.Width"),
    ("Height", ("DistanceY", 1, 1, 1, 2, 40), "Sizes.Depth"),
]:
    index = outline.addConstraint(Sketcher.Constraint(*args))
    outline.renameConstraint(index, name)
    outline.setExpression(".Constraints." + name, expression)
doc.recompute()
pad = body.newObject("PartDesign::Pad", "Plate")
pad.Profile = outline
pad.Length = 12.7
pad.setExpression("Length", "Sizes.Thick")
doc.recompute()

spots = body.newObject("Sketcher::SketchObject", "Spots")
spots.AttachmentSupport = [(origin("XY_Plane"), "")]
spots.MapMode = "FlatFace"
spots.addGeometry(Part.Circle(App.Vector(10, 20), App.Vector(0, 0, 1), 3), False)
for name, args, expression in [
    ("Bore", ("Diameter", 0, 6), "Sizes.Bore"),
    ("Across", ("DistanceX", -1, 1, 0, 3, 10), "Sizes.Margin"),
    ("Up", ("DistanceY", -1, 1, 0, 3, 20), "Outline.Constraints.Height / 2"),
]:
    index = spots.addConstraint(Sketcher.Constraint(*args))
    spots.renameConstraint(index, name)
    spots.setExpression(".Constraints." + name, expression)
doc.recompute()
hole = body.newObject("PartDesign::Hole", "Drilled")
hole.Profile = spots
hole.Reversed = True
hole.Threaded = False
hole.ThreadType = "None"
hole.DepthType = "Dimension"
hole.DrillPoint = "Flat"
hole.setExpression("Diameter", "Sizes.Bore")
hole.setExpression("Depth", "Sizes.Drill")
doc.recompute()

row = body.newObject("PartDesign::LinearPattern", "Row")
row.Originals = [hole]
row.Direction = (origin("X_Axis"), [""])
row.Mode = "Spacing"
row.Occurrences = 3
row.Offset = 20
row.setExpression("Offset", "Sizes.Pitch")
row.setExpression("Occurrences", "Sizes.Count")
body.Tip = row
doc.recompute()

doc.saveAs(os.path.join(out, "spreadsheet_drives.FCStd"))
print("volume", body.Shape.Volume, "valid", body.Shape.isValid(), "faces", len(body.Shape.Faces))
print("states", [(o.Name, o.State) for o in doc.Objects if "Invalid" in o.State])
for address, content in [
    ("B1", "=90 mm"), ("B2", "=50 mm"), ("B3", "=0.75 in"), ("B4", "=8 mm"), ("B5", "=4"),
    ("B6", "=15 mm"), ("B7", "=12 mm"), ("B9", "=5 mm"),
]:
    before = sheet.getContents(address)
    sheet.set(address, content)
    doc.recompute()
    print("edit", sheet.getAlias(address), content, "volume", body.Shape.Volume, "box", body.Shape.BoundBox)
    sheet.set(address, before)
doc.recompute()
print("restored", body.Shape.Volume)
App.closeDocument(doc.Name)
