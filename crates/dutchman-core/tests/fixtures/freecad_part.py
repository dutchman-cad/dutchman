# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Run: DUTCHMAN_FIXTURE_OUT=<dir> flatpak run --env=QT_QPA_PLATFORM=offscreen
#      --filesystem=<dir> --command=FreeCADCmd org.freecad.FreeCAD freecad_part.py
# Each document is a Part workbench tree with its inputs hidden, as the app leaves it. The
# script checks FreeCAD's volume against its own arithmetic before it keeps a document.
import math
import os
import re
import sys
import zipfile

import FreeCAD as App
import Part
import Sketcher

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)
V = App.Vector


def placed(obj, point, rotation=None):
    obj.Placement = App.Placement(V(*point), rotation or App.Rotation())
    return obj


def box(doc, name, size, point=(0, 0, 0), rotation=None):
    obj = doc.addObject("Part::Box", name)
    obj.Length, obj.Width, obj.Height = size
    return placed(obj, point, rotation)


def cylinder(doc, name, radius, height, point):
    obj = doc.addObject("Part::Cylinder", name)
    obj.Radius, obj.Height = radius, height
    return placed(obj, point)


def boolean(doc, kind, name, base, tool):
    obj = doc.addObject("Part::" + kind, name)
    obj.Base, obj.Tool = base, tool
    return obj


def multi(doc, kind, name, shapes):
    obj = doc.addObject("Part::" + kind, name)
    obj.Shapes = shapes
    return obj


def rectangle(sketch, low, high):
    corners = [V(*low, 0), V(high[0], low[1], 0), V(*high, 0), V(low[0], high[1], 0)]
    for n in range(4):
        sketch.addGeometry(Part.LineSegment(corners[n], corners[(n + 1) % 4]), False)
    for n in range(4):
        sketch.addConstraint(Sketcher.Constraint("Coincident", n, 2, (n + 1) % 4, 1))


def save(doc, name, shown, volume, failing=()):
    doc.recompute()
    bad = [obj.Name for obj in doc.Objects if not obj.isValid() and obj.Name not in failing]
    bad += [name for name in failing if not doc.getObject(name).Shape.isNull()]
    found = sum(obj.Shape.Volume for obj in shown)
    if bad or abs(found - volume) > 1e-6:
        raise RuntimeError("%s: invalid %s, volume %r" % (name, bad, found))
    path = os.path.join(out, name + ".FCStd")
    doc.saveAs(path)
    App.closeDocument(doc.Name)
    # The console saves no view settings, so write each object's visibility as the app does.
    with zipfile.ZipFile(path) as saved:
        members = [(entry, saved.read(entry)) for entry in saved.namelist()]
    text = dict(members)["Document.xml"].decode()
    objects = re.findall(r'<Object type="[^"]+" name="([^"]+)"', text)
    visible = {obj for obj in shown_names[name]}
    gui = ['<?xml version="1.0" encoding="utf-8"?>', '<Document SchemaVersion="1" HasExpansion="1">',
           '<ViewProviderData Count="%d">' % len(objects)]
    for rank, obj in enumerate(objects):
        gui.append('<ViewProvider name="%s" expanded="0" treeRank="%d"><Properties Count="1" '
                   'TransientCount="0"><Property name="Visibility" type="App::PropertyBool">'
                   '<Bool value="%s"/></Property></Properties></ViewProvider>'
                   % (obj, rank, str(obj in visible).lower()))
    gui += ['</ViewProviderData>', '<Camera settings=""/>', '</Document>', '']
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as saved:
        for entry, data in members:
            saved.writestr(entry, data)
        saved.writestr("GuiDocument.xml", "\n".join(gui))
    print("%s %r" % (name, found))


shown_names = {
    "part-cut-of-fuse": ["Cut"],
    "part-extrude": ["Extrude"],
    "part-nested": ["Common"],
    "part-reuse": ["Cut", "Common"],
    "part-solids": ["Fusion"],
    "part-refused": ["Cut", "Fillet"],
    "part-failed": ["Cut", "Fillet"],
    "part-overlap": ["Cut"],
    "part-skew": ["Cut"],
    "part-placed": ["Holder", "Cut"],
}

try:
    # A cut of a fused box and cylinder.
    doc = App.newDocument("CutOfFuse")
    fused = boolean(doc, "Fuse", "Fusion", box(doc, "Box", (30, 20, 10)),
                    cylinder(doc, "Cylinder", 6, 18, (30, 10, 0)))
    cut = boolean(doc, "Cut", "Cut", fused, cylinder(doc, "Tool", 3, 30, (30, 10, -5)))
    save(doc, "part-cut-of-fuse", [cut],
         30 * 20 * 10 - 18 * math.pi * 10 + 36 * math.pi * 18 - 9 * math.pi * 18)

    # An extruded sketch with a hole, by its own length.
    doc = App.newDocument("Extrude")
    sketch = doc.addObject("Sketcher::SketchObject", "Sketch")
    rectangle(sketch, (0, 0), (24, 16))
    sketch.addGeometry(Part.Circle(V(8, 8, 0), V(0, 0, 1), 3), False)
    extrude = doc.addObject("Part::Extrusion", "Extrude")
    extrude.Base, extrude.DirMode, extrude.LengthFwd, extrude.Solid = sketch, "Normal", 9, True
    save(doc, "part-extrude", [extrude], (24 * 16 - 9 * math.pi) * 9)

    # A common of a cut of a multi-fuse, whose name comes before the names of its inputs.
    doc = App.newDocument("Nested")
    fused = multi(doc, "MultiFuse", "Fuse",
                  [box(doc, "A", (20, 20, 10)), box(doc, "B", (20, 20, 10), (10, 10, 5))])
    cut = boolean(doc, "Cut", "Cut", fused, cylinder(doc, "C", 4, 40, (15, 15, -5)))
    common = multi(doc, "MultiCommon", "Common", [cut, box(doc, "D", (50, 50, 12), (-5, -5, 0))])
    save(doc, "part-nested", [common], 4000 + 2800 - 500 - 192 * math.pi)

    # Two results of the same two boxes, one of them placed.
    doc = App.newDocument("Reuse")
    a, b = box(doc, "A", (20, 20, 10)), box(doc, "B", (10, 10, 30), (5, 5, -5))
    cut = boolean(doc, "Cut", "Cut", a, b)
    common = placed(boolean(doc, "Common", "Common", a, b), (40, 0, 0))
    save(doc, "part-reuse", [cut, common], 3000 + 1000)

    # Whole solids off the model axes, a turned cone, a compound, a revolved sketch, and a
    # turned result.
    doc = App.newDocument("Solids")
    tilted = box(doc, "Tilted", (10, 10, 10), (20, 0, 0), App.Rotation(V(1, 1, 0), 40))
    compound = doc.addObject("Part::Compound", "Compound")
    compound.Links = [box(doc, "Box", (10, 10, 10)), tilted]
    torus = doc.addObject("Part::Torus", "Torus")
    torus.Radius1, torus.Radius2 = 9, 2
    placed(torus, (50, 0, 0), App.Rotation(V(1, 0, 0), 90))
    sphere = doc.addObject("Part::Sphere", "Sphere")
    sphere.Radius = 6
    placed(sphere, (80, 0, 0))
    cone = doc.addObject("Part::Cone", "Cone")
    cone.Radius1, cone.Radius2, cone.Height = 5, 2, 9
    placed(cone, (110, 0, 0), App.Rotation(V(1, 0, 0), 90))
    sketch = placed(doc.addObject("Sketcher::SketchObject", "Sketch"), (0, 0, 0),
                    App.Rotation(V(1, 0, 0), 90))
    rectangle(sketch, (15, 20), (18, 26))
    ring = doc.addObject("Part::Revolution", "Revolve")
    ring.Source, ring.Axis, ring.Base = sketch, V(0, 0, 1), V(0, 0, 0)
    ring.Angle, ring.Solid = 360, True
    fused = placed(multi(doc, "MultiFuse", "Fusion", [compound, torus, sphere, ring, cone]),
                   (1, 2, 3), App.Rotation(V(0, 0, 1), 90))
    save(doc, "part-solids", [fused], 2000 + 2 * math.pi ** 2 * 9 * 4 + 288 * math.pi
         + math.pi * (18 ** 2 - 15 ** 2) * 6 + 117 * math.pi)

    # A fillet Dutchman cannot rebuild, listed before a cut that it can.
    doc = App.newDocument("Refused")
    base = box(doc, "Block", (10, 10, 10), (50, 0, 0))
    fillet = doc.addObject("Part::Fillet", "Fillet")
    fillet.Base, fillet.Edges = base, [(1, 2.0, 2.0)]
    cut = boolean(doc, "Cut", "Cut", box(doc, "Slab", (20, 20, 10)),
                  cylinder(doc, "Tool", 3, 30, (10, 10, -5)))
    save(doc, "part-refused", [cut, fillet], 4000 - 90 * math.pi + 1000 - (4 - math.pi) * 10)
    # A fillet too large to compute: FreeCAD keeps it shown, with no shape.
    doc = App.newDocument("Failed")
    cut = boolean(doc, "Cut", "Cut", box(doc, "A", (10, 10, 10)),
                  box(doc, "B", (5, 5, 20), (0, 0, -5)))
    fillet = doc.addObject("Part::Fillet", "Fillet")
    fillet.Base, fillet.Edges = box(doc, "C", (10, 10, 10), (30, 0, 0)), [(1, 50.0, 50.0)]
    save(doc, "part-failed", [cut], 1000 - 250, failing=("Fillet",))

    # A compound of two boxes that overlap stays two solids: the cut takes from the first only.
    doc = App.newDocument("Overlap")
    compound = doc.addObject("Part::Compound", "Compound")
    compound.Links = [box(doc, "C", (10, 10, 10)), box(doc, "D", (10, 10, 10), (5, 0, 0))]
    cut = boolean(doc, "Cut", "Cut", compound, box(doc, "B", (2, 2, 20), (1, 1, -5)))
    save(doc, "part-overlap", [cut], 2000 - 40)

    # A square hole through a skewed cylinder.
    doc = App.newDocument("Skew")
    skewed = cylinder(doc, "Skewed", 5, 10, (0, 0, 0))
    skewed.FirstAngle = 20
    cut = boolean(doc, "Cut", "Cut", skewed, box(doc, "B", (2, 2, 20), (0, 0, -5)))
    save(doc, "part-skew", [cut], 250 * math.pi - 40)

    # A cut inside a placed App::Part.
    doc = App.newDocument("Placed")
    holder = doc.addObject("App::Part", "Holder")
    a, b = box(doc, "A", (10, 10, 10)), box(doc, "B", (5, 5, 20), (0, 0, -5))
    cut = boolean(doc, "Cut", "Cut", a, b)
    for obj in (a, b, cut):
        holder.addObject(obj)
    placed(holder, (0, 0, 50))
    save(doc, "part-placed", [cut], 1000 - 250)
    status = 0
except Exception:
    import traceback
    traceback.print_exc()
    status = 1
# The console would open its prompt now and wait.
sys.stdout.flush()
os._exit(status)
