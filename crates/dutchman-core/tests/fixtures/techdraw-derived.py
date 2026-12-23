# Synthetic fixture, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --command=FreeCADCmd org.freecad.FreeCAD techdraw-derived.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT. No installed template is copied.
# One 40 x 20 x 10 block with a step and a through hole, its front view, a section of it, a
# detail of it, a balloon, and a leader line.
import os
import shutil
import tempfile
import zipfile
import FreeCAD as App
import Part
import TechDraw

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
scratch = tempfile.mkdtemp(dir=out)
svg = os.path.join(scratch, "template.svg")
with open(svg, "w") as f:
    f.write('''<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="210mm" viewBox="0 0 297 210">
<rect x="10" y="10" width="277" height="190" fill="none" stroke="black" stroke-width="0.5"/></svg>''')
doc = App.newDocument("TechDrawDerived")
shape = Part.makeBox(40, 20, 10)
shape = shape.cut(Part.makeBox(10, 20, 5, App.Vector(30, 0, 5)))
shape = shape.cut(Part.makeCylinder(4, 10, App.Vector(10, 10, 0)))
block = doc.addObject("Part::Feature", "Block")
block.Shape = shape
page = doc.addObject("TechDraw::DrawPage", "Page")
template = doc.addObject("TechDraw::DrawSVGTemplate", "Template")
template.Template = svg
page.Template = template


def view(kind, name):
    made = doc.addObject(kind, name)
    page.addView(made)
    made.Source = [block]
    made.ScaleType = "Custom"
    made.Scale = 2
    return made


front = view("TechDraw::DrawViewPart", "Front")
front.Direction = App.Vector(0, -1, 0)
front.XDirection = App.Vector(1, 0, 0)
front.X, front.Y = 80, 150
section = view("TechDraw::DrawViewSection", "Section")
section.BaseView = front
# Cut across the front view at x = 10, through the hole, and look to the right.
section.SectionOrigin = App.Vector(10, 10, 5)
section.SectionNormal = App.Vector(-1, 0, 0)
section.Direction = App.Vector(-1, 0, 0)
section.XDirection = App.Vector(0, -1, 0)
section.SectionSymbol = "A"
section.X, section.Y = 160, 150
detail = view("TechDraw::DrawViewDetail", "Detail")
detail.BaseView = front
detail.Direction = App.Vector(0, -1, 0)
detail.XDirection = App.Vector(1, 0, 0)
detail.AnchorPoint = App.Vector(10, 0, 0)
detail.Radius = 8
detail.Reference = "B"
detail.Scale = 4
detail.X, detail.Y = 230, 70
doc.recompute()
balloon = doc.addObject("TechDraw::DrawViewBalloon", "Balloon")
balloon.SourceView = front
page.addView(balloon)
balloon.Text = "1"
# The front view is 40 x 10 about its center: (20, 5) is its top right corner before the step.
balloon.OriginX, balloon.OriginY = 10, 5
balloon.X, balloon.Y = 25, 20
leader = doc.addObject("TechDraw::DrawLeaderLine", "Leader")
page.addView(leader)
leader.LeaderParent = front
leader.X, leader.Y = -20, -5
leader.WayPoints = [App.Vector(0, 0, 0), App.Vector(-10, 15, 0), App.Vector(-25, 15, 0)]
leader.Scalable = False
leader.AutoHorizontal = False
doc.recompute()
# What FreeCAD draws, printed so the fixture's facts can be checked by eye.
for made in (front, section, detail):
    edges = made.getVisibleEdges()
    if not edges:
        raise RuntimeError(made.Name + " drew nothing")
    box = Part.makeCompound(edges).BoundBox
    print(made.Name, round(box.XMin, 3), round(box.XMax, 3), round(box.YMin, 3), round(box.YMax, 3))
saved = os.path.join(scratch, "saved.FCStd")
doc.saveAs(saved)
App.closeDocument(doc.Name)
# The template link holds the path it was read from; keep only its name.
with zipfile.ZipFile(saved) as source:
    with zipfile.ZipFile(os.path.join(out, "techdraw-derived.FCStd"), "w", zipfile.ZIP_DEFLATED) as fixture:
        for member in source.namelist():
            data = source.read(member)
            if member == "Document.xml":
                data = data.replace((scratch + os.sep).encode(), b"")
            fixture.writestr(member, data)
shutil.rmtree(scratch)
