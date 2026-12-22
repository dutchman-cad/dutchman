# Synthetic fixture, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --command=FreeCADCmd org.freecad.FreeCAD techdraw-dimensions.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT. No installed template is copied.
# Two identical 30 x 20 x 10 boxes stored at the origin: "Loose" is there, and "Held" is in
# a part placed 100 mm away. Each has a front view and a toleranced horizontal dimension.
import os
import shutil
import tempfile
import zipfile
import FreeCAD as App
import TechDraw

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
scratch = tempfile.mkdtemp(dir=out)
svg = os.path.join(scratch, "template.svg")
with open(svg, "w") as f:
    f.write('''<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="210mm" viewBox="0 0 297 210">
<rect x="10" y="10" width="277" height="190" fill="none" stroke="black" stroke-width="0.5"/></svg>''')
doc = App.newDocument("TechDrawDimensions")
boxes = {}
for name in ("Loose", "Held"):
    box = doc.addObject("Part::Box", name)
    box.Length, box.Width, box.Height = 30, 20, 10
    boxes[name] = box
part = doc.addObject("App::Part", "Placed")
part.addObject(boxes["Held"])
part.Placement = App.Placement(App.Vector(100, 0, 0), App.Rotation())
page = doc.addObject("TechDraw::DrawPage", "Page")
template = doc.addObject("TechDraw::DrawSVGTemplate", "Template")
template.Template = svg
page.Template = template
for name, x in (("Loose", 60), ("Held", 150)):
    view = doc.addObject("TechDraw::DrawViewPart", name + "Front")
    view.Source = [boxes[name]]
    view.Direction = App.Vector(0, -1, 0)
    view.XDirection = App.Vector(1, 0, 0)
    page.addView(view)
    view.ScaleType = "Custom"
    view.Scale = 2
    view.X, view.Y = x, 150
doc.recompute()
for name, x in (("Loose", 60), ("Held", 150)):
    view = doc.getObject(name + "Front")
    dimension = doc.addObject("TechDraw::DrawViewDimension", name + "Length")
    dimension.Type = "DistanceX"
    dimension.MeasureType = "Projected"
    dimension.References2D = [(view, ("Edge2",))]
    page.addView(dimension)
    dimension.EqualTolerance = False
    dimension.OverTolerance = 0.2
    dimension.UnderTolerance = -0.1
    dimension.X, dimension.Y = 0, -25
doc.recompute()
for name in ("Loose", "Held"):
    if abs(doc.getObject(name + "Length").getRawValue() - 30.0) > 1e-7:
        raise RuntimeError("Expected a 30 mm dimension; check the edge numbering of " + name)
saved = os.path.join(scratch, "saved.FCStd")
doc.saveAs(saved)
App.closeDocument(doc.Name)
# The template link holds the path it was read from; keep only its name.
with zipfile.ZipFile(saved) as source:
    with zipfile.ZipFile(os.path.join(out, "techdraw-dimensions.FCStd"), "w", zipfile.ZIP_DEFLATED) as fixture:
        for member in source.namelist():
            data = source.read(member)
            if member == "Document.xml":
                data = data.replace((scratch + os.sep).encode(), b"")
            fixture.writestr(member, data)
shutil.rmtree(scratch)
