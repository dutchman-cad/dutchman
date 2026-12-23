# Synthetic fixture, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --command=FreeCADCmd org.freecad.FreeCAD freecad-variable-formulas.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
#
# A 20 x 10 mm block whose thickness comes from variables written with what FreeCAD and
# SolidCraft read differently: `log` is the natural logarithm, a sign binds tighter than a
# power, powers go from the left, and a whole-number property is rounded.
import math
import os
import FreeCAD as App
import Part
import Sketcher

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)

doc = App.newDocument("VariableFormulas")
sizes = doc.addObject("App::VarSet", "Sizes")
for name, kind, value in [
    ("Base", "App::PropertyFloat", 100.0),
    ("Natural", "App::PropertyFloat", "log(Base)"),
    ("Squared", "App::PropertyFloat", "-2^2"),
    ("Tower", "App::PropertyFloat", "2^3^2"),
    ("Flipped", "App::PropertyFloat", "-Base^2"),
    ("Count", "App::PropertyInteger", "Base / 40"),
    (
        "Thick",
        "App::PropertyLength",
        "(Natural + Squared) * 1 mm + Tower * 0.1 mm + Flipped * 0.0001 mm + Count * 1 mm",
    ),
]:
    sizes.addProperty(kind, name, "Sizes")
    if isinstance(value, str):
        sizes.setExpression(name, value)
    else:
        setattr(sizes, name, value)
    doc.recompute()

body = doc.addObject("PartDesign::Body", "Body")
sketch = body.newObject("Sketcher::SketchObject", "Sketch")
corners = [App.Vector(0, 0), App.Vector(20, 0), App.Vector(20, 10), App.Vector(0, 10)]
for index in range(4):
    sketch.addGeometry(Part.LineSegment(corners[index], corners[(index + 1) % 4]), False)
for index in range(4):
    sketch.addConstraint(Sketcher.Constraint("Coincident", index, 2, (index + 1) % 4, 1))
for index, kind in enumerate(["Horizontal", "Vertical", "Horizontal", "Vertical"]):
    sketch.addConstraint(Sketcher.Constraint(kind, index))
sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -1, 1))
sketch.addConstraint(Sketcher.Constraint("DistanceX", 0, 1, 0, 2, 20))
sketch.addConstraint(Sketcher.Constraint("DistanceY", 1, 1, 1, 2, 10))
pad = body.newObject("PartDesign::Pad", "Pad")
pad.Profile = sketch
pad.setExpression("Length", "Sizes.Thick")
doc.recompute()

thick = math.log(100) + 4 + 6.4 + 1 + 3
assert (sizes.Squared, sizes.Tower, sizes.Flipped, sizes.Count) == (4, 64, 10000, 3)
assert abs(body.Shape.Volume - 200 * thick) < 1e-6, body.Shape.Volume
print("volume", body.Shape.Volume)
for name, expression in sizes.ExpressionEngine:
    print(name, "=", expression)
doc.saveAs(os.path.join(out, "freecad-variable-formulas.FCStd"))
