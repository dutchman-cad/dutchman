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
# Cut across the front view at x = 35, in the step, and look to the right. The kept half is
# 20 x 5, so a wrong side or a wrong anchor shows.
section.SectionOrigin = App.Vector(35, 0, 0)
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


def save(document, name, hidden=()):
    saved = os.path.join(scratch, "saved.FCStd")
    document.saveAs(saved)
    App.closeDocument(document.Name)
    # The template link holds the path it was read from; keep only its name. FreeCAD's
    # window also saves what is hidden in GuiDocument.xml, which this program does not write.
    with zipfile.ZipFile(saved) as source:
        with zipfile.ZipFile(os.path.join(out, name), "w", zipfile.ZIP_DEFLATED) as fixture:
            for member in source.namelist():
                if member == "GuiDocument.xml" and hidden:
                    continue
                data = source.read(member)
                if member == "Document.xml":
                    data = data.replace((scratch + os.sep).encode(), b"")
                fixture.writestr(member, data)
            if hidden:
                providers = "".join(
                    f'<ViewProvider name="{provider}" expanded="0"><Properties Count="1">'
                    '<Property name="Visibility" type="App::PropertyBool">'
                    '<Bool value="false"/></Property></Properties></ViewProvider>'
                    for provider in hidden
                )
                fixture.writestr(
                    "GuiDocument.xml",
                    '<?xml version="1.0" encoding="utf-8"?><Document SchemaVersion="1">'
                    f'<ViewProviderData Count="{len(hidden)}">{providers}'
                    "</ViewProviderData></Document>",
                )


def sectioned(name, build):
    """A document holding what `build` makes, its front view and a section of it at x = 10."""
    document = App.newDocument(name)
    shown = build(document)
    sheet = document.addObject("TechDraw::DrawPage", "Page")
    border = document.addObject("TechDraw::DrawSVGTemplate", "Template")
    border.Template = svg
    sheet.Template = border
    made = []
    for kind, label, x in (("TechDraw::DrawViewPart", "Front", 80), ("TechDraw::DrawViewSection", "Section", 160)):
        item = document.addObject(kind, label)
        sheet.addView(item)
        item.Source = [shown]
        item.ScaleType = "Custom"
        item.Scale = 2
        item.X, item.Y = x, 150
        made.append(item)
    base, cut = made
    base.Direction = App.Vector(0, -1, 0)
    base.XDirection = App.Vector(1, 0, 0)
    cut.BaseView = base
    cut.SectionOrigin = App.Vector(10, 10, 5)
    cut.SectionNormal = App.Vector(-1, 0, 0)
    cut.Direction = App.Vector(-1, 0, 0)
    cut.XDirection = App.Vector(0, -1, 0)
    cut.SectionSymbol = "A"
    document.recompute()
    return document


def drilled(document):
    """A box less a cylinder, both inputs hidden as FreeCAD's window hides them."""
    box = document.addObject("Part::Box", "Box")
    box.Length, box.Width, box.Height = 40, 20, 10
    drill = document.addObject("Part::Cylinder", "Drill")
    drill.Radius, drill.Height = 4, 10
    drill.Placement = App.Placement(App.Vector(10, 10, 0), App.Rotation())
    cut = document.addObject("Part::Cut", "Cut")
    cut.Base, cut.Tool = box, drill
    box.Visibility = drill.Visibility = False
    return cut


def linked(document):
    """A block, and a link copy of it beside it that the views do not show."""
    original = document.addObject("Part::Feature", "Block")
    original.Shape = shape
    copy = document.addObject("App::Link", "Copy")
    copy.setLink(original)
    copy.Placement = App.Placement(App.Vector(0, 40, 0), App.Rotation())
    return original


save(doc, "techdraw-derived.FCStd")
save(sectioned("Hidden", drilled), "techdraw-derived-hidden.FCStd", hidden=("Box", "Drill"))
save(sectioned("Linked", linked), "techdraw-derived-copy.FCStd")
shutil.rmtree(scratch)
