# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --command=FreeCADCmd org.freecad.FreeCAD freecad-variable-sets.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
#
# A 40 x 20 x 10 mm plate whose sizes come from two variable sets and from a property added
# to the sketch. Both sets have a property named Width. The Trim set is inside an App::Part.
# The second document is the same plate after Plate.Width changes from 40 to 50 mm.
# The third has two 20 x 10 x 10 mm blocks, in two bodies, whose size comes from one set. Its
# Length has the name and the value of the pads' own Length. Each body is in an App::Part. The
# fourth is the same without the App::Parts.
import os
import FreeCAD as App
import Part
import Sketcher

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)

doc = App.newDocument("VariableSets")
plate = doc.addObject("App::VarSet", "Plate")
plate.Label = "Plate sizes"
plate.addProperty("App::PropertyLength", "Width", "Sizes", "Overall width of the plate")
plate.addProperty("App::PropertyDistance", "Depth", "Sizes", "Half the width")
plate.addProperty("App::PropertyAngle", "Slope", "Sizes", "Not used by the shape")
plate.addProperty("App::PropertyFloat", "Ratio", "Sizes", "Multiplies the trim")
plate.addProperty("App::PropertyInteger", "Count", "Sizes", "Tens of millimeters along the plate")
plate.addProperty("App::PropertyBool", "Rounded", "Sizes", "Whether the corners are rounded")
plate.addProperty("App::PropertyArea", "Footprint", "Sizes", "Area of the plate")
plate.Width = 40
plate.Slope = 30
plate.Ratio = 1.5
plate.Count = 2
plate.Rounded = True
plate.Footprint = 800
plate.setExpression("Depth", "Width / 2")

part = doc.addObject("App::Part", "Holder")
trim = doc.addObject("App::VarSet", "Trim")
trim.addProperty("App::PropertyLength", "Width", "Sizes", "Width of the trim")
trim.Width = 4
part.addObject(trim)

body = doc.addObject("PartDesign::Body", "Body")
sketch = body.newObject("Sketcher::SketchObject", "Sketch")
sketch.addProperty("App::PropertyLength", "Extra", "Sizes", "Taken off the thickness")
sketch.Extra = 1
corners = [App.Vector(0, 0), App.Vector(40, 0), App.Vector(40, 20), App.Vector(0, 20)]
for index in range(4):
    sketch.addGeometry(Part.LineSegment(corners[index], corners[(index + 1) % 4]), False)
for index in range(4):
    sketch.addConstraint(Sketcher.Constraint("Coincident", index, 2, (index + 1) % 4, 1))
for index, kind in enumerate(["Horizontal", "Vertical", "Horizontal", "Vertical"]):
    sketch.addConstraint(Sketcher.Constraint(kind, index))
sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -1, 1))
width = sketch.addConstraint(Sketcher.Constraint("DistanceX", 0, 1, 0, 2, 40))
sketch.renameConstraint(width, "across")
depth = sketch.addConstraint(Sketcher.Constraint("DistanceY", 1, 1, 1, 2, 20))
sketch.renameConstraint(depth, "along")
sketch.setExpression("Constraints.across", "<<Plate sizes>>.Width")
sketch.setExpression("Constraints.along", "Plate.Count * 10")
pad = body.newObject("PartDesign::Pad", "Pad")
pad.Profile = sketch
pad.setExpression("Length", "Plate.Depth / 4 + Trim.Width * Plate.Ratio - Sketch.Extra")

for name, size, volume in [
    ("freecad-variable-sets", 40, 40 * 20 * 10),
    ("freecad-variable-sets-width-50", 50, 50 * 20 * 11.25),
]:
    plate.Width = size
    doc.recompute()
    assert abs(body.Shape.Volume - volume) < 1e-6, (name, body.Shape.Volume)
    print(name, body.Shape.Volume, sketch.FullyConstrained)
    doc.saveAs(os.path.join(out, name + ".FCStd"))

for title, name, parts in [
    ("SharedVariables", "freecad-variable-sets-two-bodies", True),
    ("LooseBodies", "freecad-variable-sets-loose-bodies", False),
]:
    doc = App.newDocument(title)
    sizes = doc.addObject("App::VarSet", "Sizes")
    sizes.addProperty("App::PropertyLength", "Size", "Sizes", "Width of each block")
    sizes.addProperty("App::PropertyLength", "Length", "Sizes", "Height of each block")
    sizes.Size = 20
    sizes.Length = 10
    bodies = []
    for left in (0, 30):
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
        width = sketch.addConstraint(Sketcher.Constraint("DistanceX", 0, 1, 0, 2, 20))
        sketch.addConstraint(Sketcher.Constraint("DistanceY", 1, 1, 1, 2, 10))
        sketch.renameConstraint(width, "across")
        sketch.setExpression("Constraints.across", "Sizes.Size")
        pad = body.newObject("PartDesign::Pad", "Raise")
        pad.Profile = sketch
        pad.setExpression("Length", "Sizes.Length")
        if parts:
            holder = doc.addObject("App::Part", "Holder")
            holder.addObject(body)
        bodies.append(body)

    for size, length in [(24, 15), (20, 10)]:
        sizes.Size = size
        sizes.Length = length
        doc.recompute()
        for body in bodies:
            assert abs(body.Shape.Volume - size * 10 * length) < 1e-6, body.Shape.Volume
            print(body.Name, size, length, body.Shape.Volume)
    doc.saveAs(os.path.join(out, name + ".FCStd"))
