# SPDX-License-Identifier: CC0-1.0
"""Author the external-geometry FreeCAD documents beside this script.

Each document is a PartDesign Body whose second sketch uses an edge or a vertex of the part
as external geometry and constrains its own geometry to it. Run it in FreeCAD:

    freecadcmd external_geometry.py

`EXTERNAL_GEOMETRY_OUT` names another output folder. The volume of each part is printed.
"""

import os

import FreeCAD as App
import Part
import Sketcher
from FreeCAD import Vector as V

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.environ.get("EXTERNAL_GEOMETRY_OUT", HERE)


def rectangle(sketch, x0, y0, x1, y1):
    """A dimensioned rectangle whose first corner is held from the sketch origin."""
    corners = [V(x0, y0, 0), V(x1, y0, 0), V(x1, y1, 0), V(x0, y1, 0)]
    first = sketch.GeometryCount
    for i in range(4):
        sketch.addGeometry(Part.LineSegment(corners[i], corners[(i + 1) % 4]), False)
    for i in range(4):
        sketch.addConstraint(
            Sketcher.Constraint("Coincident", first + i, 2, first + (i + 1) % 4, 1)
        )
    for i in (0, 2):
        sketch.addConstraint(Sketcher.Constraint("Horizontal", first + i))
    for i in (1, 3):
        sketch.addConstraint(Sketcher.Constraint("Vertical", first + i))
    return first


def start(name):
    doc = App.newDocument(name)
    body = doc.addObject("PartDesign::Body", "Body")
    return doc, body


def sketch_on(doc, body, support, name):
    sketch = body.newObject("Sketcher::SketchObject", name)
    sketch.AttachmentSupport = support
    sketch.MapMode = "FlatFace"
    doc.recompute()
    return sketch


def plate(doc, body, width=40, depth=30, height=10):
    """A plate from the origin, `width` by `depth` by `height`."""
    xy = [o for o in body.Origin.OriginFeatures if o.Name.startswith("XY_Plane")][0]
    base = sketch_on(doc, body, (xy, [""]), "Base")
    rectangle(base, 0, 0, width, depth)
    base.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -1, 1))
    base.addConstraint(Sketcher.Constraint("DistanceX", 0, 1, 0, 2, width))
    base.addConstraint(Sketcher.Constraint("DistanceY", 1, 1, 1, 2, depth))
    pad = body.newObject("PartDesign::Pad", "Pad")
    pad.Profile = base
    pad.Length = height
    doc.recompute()
    return pad


def face_at(shape, point):
    vertex = Part.Vertex(point)
    return next(
        f"Face{i}" for i, f in enumerate(shape.Faces, 1) if f.distToShape(vertex)[0] < 1e-7
        and f.normalAt(0, 0).z > 0.9
    )


def edge_at(shape, point):
    vertex = Part.Vertex(point)
    return next(f"Edge{i}" for i, e in enumerate(shape.Edges, 1) if e.distToShape(vertex)[0] < 1e-7)


def vertex_at(shape, point):
    return next(
        f"Vertex{i}" for i, v in enumerate(shape.Vertexes, 1) if v.Point.distanceToPoint(point) < 1e-7
    )


def pocket(doc, body, sketch, depth=None):
    cut = body.newObject("PartDesign::Pocket", "Pocket")
    cut.Profile = sketch
    if depth is None:
        cut.Type = "ThroughAll"
    else:
        cut.Length = depth
    doc.recompute()
    return cut


def circle(sketch, x, y, radius):
    index = sketch.addGeometry(Part.Circle(V(x, y, 0), V(0, 0, 1), radius), False)
    sketch.addConstraint(Sketcher.Constraint("Radius", index, radius))
    return index


def straight_edge():
    """A hole 8 mm from a projected side of the plate and 7 mm from another."""
    doc, body = start("external_edge")
    pad = plate(doc, body)
    top = face_at(pad.Shape, V(20, 15, 10))
    sketch = sketch_on(doc, body, (pad, [top]), "Holes")
    sketch.addExternal(pad.Name, edge_at(pad.Shape, V(40, 15, 10)))
    sketch.addExternal(pad.Name, edge_at(pad.Shape, V(20, 30, 10)))
    hole = circle(sketch, 32, 23, 3)
    sketch.addConstraint(Sketcher.Constraint("Distance", hole, 3, -3, 8))
    sketch.addConstraint(Sketcher.Constraint("Distance", hole, 3, -4, 7))
    return doc, pocket(doc, body, sketch)


def circle_edge():
    """A hole concentric with a disk's projected rim, half its radius."""
    doc, body = start("external_circle")
    xy = [o for o in body.Origin.OriginFeatures if o.Name.startswith("XY_Plane")][0]
    base = sketch_on(doc, body, (xy, [""]), "Base")
    disk = circle(base, 12, 9, 16)
    base.addConstraint(Sketcher.Constraint("DistanceX", -1, 1, disk, 3, 12))
    base.addConstraint(Sketcher.Constraint("DistanceY", -1, 1, disk, 3, 9))
    pad = body.newObject("PartDesign::Pad", "Pad")
    pad.Profile = base
    pad.Length = 6
    doc.recompute()
    top = face_at(pad.Shape, V(12, 9, 6))
    sketch = sketch_on(doc, body, (pad, [top]), "Bore")
    sketch.addExternal(pad.Name, edge_at(pad.Shape, V(12, 25, 6)))
    hole = circle(sketch, 12, 9, 5)
    sketch.addConstraint(Sketcher.Constraint("Coincident", hole, 3, -3, 3))
    return doc, pocket(doc, body, sketch, 4)


def vertex():
    """A hole placed 9 mm and 6 mm from a projected corner of the plate."""
    doc, body = start("external_vertex")
    pad = plate(doc, body)
    top = face_at(pad.Shape, V(20, 15, 10))
    sketch = sketch_on(doc, body, (pad, [top]), "Hole")
    sketch.addExternal(pad.Name, vertex_at(pad.Shape, V(40, 30, 10)))
    hole = circle(sketch, 31, 24, 4)
    sketch.addConstraint(Sketcher.Constraint("DistanceX", hole, 3, -3, 1, 9))
    sketch.addConstraint(Sketcher.Constraint("DistanceY", hole, 3, -3, 1, 6))
    return doc, pocket(doc, body, sketch)


def edge_changed_later():
    """The straight-edge part, whose projected edge a later chamfer takes away."""
    doc, cut = straight_edge()
    doc.Label = "external_edge_changed"
    body = doc.getObject("Body")
    chamfer = body.newObject("PartDesign::Chamfer", "Chamfer")
    chamfer.Base = (cut, [edge_at(cut.Shape, V(40, 15, 10))])
    chamfer.Size = 2
    doc.recompute()
    return doc, chamfer


def defining():
    """A step along a side of the plate, whose profile a defining projected edge closes."""
    doc, body = start("external_defining")
    pad = plate(doc, body)
    top = face_at(pad.Shape, V(20, 15, 10))
    sketch = sketch_on(doc, body, (pad, [top]), "Step")
    sketch.addExternal(pad.Name, edge_at(pad.Shape, V(40, 15, 10)), True)
    low, high = sorted((1, 2), key=lambda n: sketch.getPoint(-3, n).y)
    for a, b in (((40, 0), (25, 0)), ((25, 0), (25, 30)), ((25, 30), (40, 30))):
        sketch.addGeometry(Part.LineSegment(V(*a, 0), V(*b, 0)), False)
    sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -3, low))
    sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 2, 1, 1))
    sketch.addConstraint(Sketcher.Constraint("Coincident", 1, 2, 2, 1))
    sketch.addConstraint(Sketcher.Constraint("Coincident", 2, 2, -3, high))
    sketch.addConstraint(Sketcher.Constraint("Horizontal", 0))
    sketch.addConstraint(Sketcher.Constraint("Vertical", 1))
    sketch.addConstraint(Sketcher.Constraint("Horizontal", 2))
    sketch.addConstraint(Sketcher.Constraint("Distance", 1, 1, -3, 15))
    return doc, pocket(doc, body, sketch, 4)


def edge_removed_earlier():
    """A hole placed from an edge of the plate that a chamfer before the sketch took away."""
    doc, body = start("external_edge_removed")
    pad = plate(doc, body)
    edge = edge_at(pad.Shape, V(40, 15, 10))
    chamfer = body.newObject("PartDesign::Chamfer", "Chamfer")
    chamfer.Base = (pad, [edge])
    chamfer.Size = 2
    doc.recompute()
    top = face_at(chamfer.Shape, V(20, 15, 10))
    sketch = sketch_on(doc, body, (chamfer, [top]), "Hole")
    sketch.addExternal(pad.Name, edge)
    hole = circle(sketch, 30, 12, 3)
    sketch.addConstraint(Sketcher.Constraint("Distance", hole, 3, -3, 10))
    sketch.addConstraint(Sketcher.Constraint("DistanceY", -1, 1, hole, 3, 12))
    return doc, pocket(doc, body, sketch)


def broken():
    """A hole whose sketch keeps a reference to a chamfer edge the part no longer has."""
    doc, body = start("external_broken")
    pad = plate(doc, body)
    chamfer = body.newObject("PartDesign::Chamfer", "Chamfer")
    chamfer.Base = (pad, [edge_at(pad.Shape, V(40, 15, 10))])
    chamfer.Size = 2
    doc.recompute()
    xy = [o for o in body.Origin.OriginFeatures if o.Name.startswith("XY_Plane")][0]
    sketch = sketch_on(doc, body, (xy, [""]), "Hole")
    sketch.addExternal(chamfer.Name, edge_at(chamfer.Shape, V(38, 15, 10)))
    hole = circle(sketch, 14, 11, 3)
    sketch.addConstraint(Sketcher.Constraint("DistanceX", -1, 1, hole, 3, 14))
    sketch.addConstraint(Sketcher.Constraint("DistanceY", -1, 1, hole, 3, 11))
    cut = pocket(doc, body, sketch)
    cut.Midplane = True
    chamfer.Base = (pad, [edge_at(pad.Shape, V(0, 15, 10))])
    doc.recompute()
    return doc, cut


def corner():
    """A wedge cut whose profile is closed by two defining edges that meet: a side of the plate,
    and a line of a helper sketch, which is no edge of the model."""
    doc, body = start("external_corner")
    pad = plate(doc, body)
    top = face_at(pad.Shape, V(20, 15, 10))
    guide = sketch_on(doc, body, (pad, [top]), "Guide")
    guide.addGeometry(Part.LineSegment(V(40, 30, 0), V(10, 20, 0)), False)
    doc.recompute()
    sketch = sketch_on(doc, body, (pad, [top]), "Step")
    sketch.addExternal(pad.Name, edge_at(pad.Shape, V(40, 15, 10)), True)
    sketch.addExternal(guide.Name, "Edge1", True)
    low = min((1, 2), key=lambda n: sketch.getPoint(-3, n).y)
    far = min((1, 2), key=lambda n: sketch.getPoint(-4, n).x)
    sketch.addGeometry(Part.LineSegment(V(10, 20, 0), V(40, 0, 0)), False)
    sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 1, -4, far))
    sketch.addConstraint(Sketcher.Constraint("Coincident", 0, 2, -3, low))
    return doc, pocket(doc, body, sketch, 4)


def placed():
    """The straight-edge part in an App::Part that a link places a second time: an assembly."""
    doc, cut = straight_edge()
    doc.Label = "external_placed"
    part = doc.addObject("App::Part", "Part")
    part.addObject(doc.getObject("Body"))
    doc.recompute()
    link = doc.addObject("App::Link", "Copy")
    link.LinkedObject = part
    link.Placement = App.Placement(V(60, 0, 0), App.Rotation())
    doc.recompute()
    return doc, cut


def main():
    for build in (straight_edge, circle_edge, vertex, edge_changed_later, edge_removed_earlier,
                  defining, broken, corner, placed):
        doc, tip = build()
        name = {
            "straight_edge": "edge",
            "circle_edge": "circle",
            "edge_changed_later": "edge_changed",
            "edge_removed_earlier": "edge_removed",
        }.get(build.__name__, build.__name__)
        states = [(o.Name, o.State) for o in doc.Objects if "Invalid" in o.State or "Error" in o.State]
        print(name, tip.Shape.Volume, tip.Shape.isValid(), states,
              [(s.Name, s.solve(), s.FullyConstrained) for s in doc.findObjects("Sketcher::SketchObject")])
        doc.saveAs(os.path.join(OUT, f"{name}.FCStd"))


main()
