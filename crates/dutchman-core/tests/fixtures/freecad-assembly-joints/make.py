# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Run: flatpak run --env=QT_QPA_PLATFORM=offscreen --command=FreeCADCmd org.freecad.FreeCAD make.py
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
#
# Each document is one Assembly: a grounded base, one or more boxes or cylinders, and the
# joints its file name says. Every part starts where its joints hold it, away from their zero,
# and FreeCAD's solver must agree: a solve that fails or moves a part stops the script.
import os
import sys
import traceback

import FreeCAD as App
import JointObject

OUT = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
V = App.Vector
IDENTITY = App.Placement()


def at(x=0, y=0, z=0, axis=(0, 0, 1), degrees=0):
    return App.Placement(V(x, y, z), App.Rotation(V(*axis), degrees))


# A connector that points the other way: half a turn about its x axis.
REVERSED = at(axis=(1, 0, 0), degrees=180)
# Where the base stands and where its connector is. Nothing is along a world axis.
BASE = at(10, 20, 30, (1, 2, 3), 25)
ON_BASE = at(20, 10, 5, (1, 0, 0), 30)
# Where the connector is on a part that a joint moves.
ON_PART = at(3, 4, 0, (0, 1, 0), 20)


class Document:
    def __init__(self, name):
        self.name = name
        self.doc = App.newDocument(name.replace("-", "_"))
        self.assembly = self.doc.addObject("Assembly::AssemblyObject", "Assembly")
        self.groups = {}
        self.parts = []

    def part(self, name, placement, shape="Box", size=(20, 10, 5), owner=None):
        part = (owner or self.assembly).newObject("App::Part", name)
        solid = part.newObject("Part::" + shape, name + "Shape")
        if shape == "Box":
            solid.Length, solid.Width, solid.Height = size
        else:
            solid.Radius, solid.Height = size
        part.Placement = placement
        self.parts.append(part)
        return part

    def group(self, assembly=None):
        assembly = assembly or self.assembly
        if assembly.Name not in self.groups:
            self.groups[assembly.Name] = assembly.newObject("Assembly::JointGroup", "Joints")
        return self.groups[assembly.Name]

    def ground(self, part, assembly=None):
        joint = self.group(assembly).newObject("App::FeaturePython", "GroundedJoint")
        JointObject.GroundedJoint(joint, part)

    def joint(self, kind, label, a, b, frame_a, frame_b, assembly=None, detached=True, **values):
        """`a` and `b` are parts, or a part and an element of it."""
        joint = self.group(assembly).newObject("App::FeaturePython", "Joint")
        JointObject.Joint(joint, JointObject.JointTypes.index(kind))
        joint.Label = label
        for number, side, frame in ((1, a, frame_a), (2, b, frame_b)):
            part, element = side if isinstance(side, tuple) else (side, "")
            setattr(joint, "Detach%d" % number, detached)
            setattr(joint, "Reference%d" % number, (part, [element, element]))
            setattr(joint, "Placement%d" % number, frame)
        for name, value in values.items():
            setattr(joint, name, value)
            if name.endswith(("Min", "Max")):
                setattr(joint, "Enable" + name, True)
        return joint

    def save(self, assemblies=()):
        before = [App.Placement(part.Placement) for part in self.parts]
        self.doc.recompute()
        for assembly in [*assemblies, self.assembly]:
            status = assembly.solve()
            if status != 0:
                raise RuntimeError("%s: the solver returned %s" % (self.name, status))
        for part, placed in zip(self.parts, before):
            moved = (part.Placement.Base - placed.Base).Length
            if moved > 1e-6 or not part.Placement.Rotation.isSame(placed.Rotation, 1e-6):
                raise RuntimeError("%s: %s moved %g mm" % (self.name, part.Name, moved))
        self.doc.recompute()
        self.doc.saveAs(os.path.join(OUT, self.name + ".FCStd"))
        App.closeDocument(self.doc.Name)


def pair(name, kind, motion, frame_b=ON_PART, **values):
    """A grounded base and an arm, `motion` away from where their connectors meet."""
    made = Document(name)
    base = made.part("Base", BASE)
    arm = made.part("Arm", BASE * ON_BASE * motion * frame_b.inverse())
    made.ground(base)
    made.joint(kind, "Test joint", base, arm, ON_BASE, frame_b, **values)
    made.save()


def distance(name, shapes, elements, gap, frame_b=IDENTITY, motion=IDENTITY):
    """A Distance joint between elements of two parts, whose types choose what it holds."""
    made = Document(name)
    sizes = {"Box": (20, 10, 5), "Cylinder": (4, 15)}
    base = made.part("Base", BASE, shapes[0], sizes[shapes[0]])
    frame_a = at(0, 0, sizes[shapes[0]][-1]) if shapes[0] == "Box" else IDENTITY
    arm = made.part(
        "Arm", BASE * frame_a * motion * frame_b.inverse(), shapes[1], sizes[shapes[1]])
    made.ground(base)
    made.joint(
        "Distance", "Test joint", (base, "BaseShape." + elements[0]),
        (arm, "ArmShape." + elements[1]), frame_a, frame_b, Distance=gap)
    made.save()


def wheels(name, kind, teeth, second_reversed):
    """Two wheels on one base, 30 mm apart, and the joint that couples their turning."""
    made = Document(name)
    base = made.part("Base", BASE, size=(60, 40, 5))
    centers = [at(15, 20, 5), at(45, 20, 5)]
    made.ground(base)
    parts = []
    for number, (center, radius) in enumerate(zip(centers, teeth), 1):
        wheel = made.part("Wheel%d" % number, BASE * center * at(degrees=10 * number),
                          "Cylinder", (radius, 4))
        flip = REVERSED if number == 2 and second_reversed else IDENTITY
        made.joint("Revolute", "Axle %d" % number, base, wheel, center * flip, flip)
        parts.append((wheel, flip))
    (first, frame_a), (second, frame_b) = parts
    made.joint(kind, "Test joint", first, second, frame_a, frame_b,
               Distance=teeth[0], Distance2=teeth[1])
    made.save()


def turning_and_sliding(name, kind, size, slide):
    """A part that turns and one that slides along `slide`, and the joint that couples them."""
    made = Document(name)
    base = made.part("Base", BASE, size=(60, 40, 5))
    made.ground(base)
    center = at(15, 20, 5)
    turning = made.part("Turning", BASE * center * at(degrees=15), "Cylinder", (8, 4))
    made.joint("Revolute", "Axle", base, turning, center, IDENTITY)
    rail = center * slide
    sliding = made.part("Sliding", BASE * rail * at(z=6), size=(6, 6, 30))
    made.joint("Slider", "Rail", base, sliding, rail, IDENTITY, LengthMin=-40, LengthMax=60)
    if kind == "RackPinion":
        made.joint(kind, "Test joint", sliding, turning, IDENTITY, IDENTITY, Distance=size)
    else:
        made.joint(kind, "Test joint", turning, sliding, IDENTITY, IDENTITY, Distance=size)
    made.save()


def sub_assembly(name):
    """A hinge that belongs to a sub-assembly, and the sub-assembly on a slider."""
    made = Document(name)
    base = made.part("Base", BASE)
    made.ground(base)
    inner = made.assembly.newObject("Assembly::AssemblyObject", "Inner")
    inner.Placement = BASE * ON_BASE * at(z=8)
    made.parts.append(inner)
    frame = made.part("Frame", IDENTITY, owner=inner)
    leaf = made.part("Leaf", ON_BASE * at(degrees=35) * ON_PART.inverse(), owner=inner)
    made.ground(frame, inner)
    made.joint("Revolute", "Inner hinge", frame, leaf, ON_BASE, ON_PART, assembly=inner,
               AngleMin=-10, AngleMax=70)
    made.joint("Slider", "Outer rail", base, inner, ON_BASE, IDENTITY,
               LengthMin=0, LengthMax=25)
    made.save([inner])


def attached(name):
    """Connectors on picked faces, each with an offset, and a second, suppressed joint."""
    made = Document(name)
    base = made.part("Base", BASE)
    offset = at(2, 1, 3, degrees=15)
    face = at(10, 5, 5)
    arm = made.part("Arm", BASE * face * offset * at(degrees=20) * face.inverse())
    made.ground(base)
    joint = made.joint("Revolute", "Test joint", (base, "BaseShape.Face6"),
                       (arm, "ArmShape.Face6"), face * offset, face, detached=False,
                       Offset1=offset)
    made.joint("Fixed", "Switched off", base, arm, IDENTITY, IDENTITY, Suppressed=True)
    made.save()
    return joint


def main():
    os.makedirs(OUT, exist_ok=True)
    pair("fixed", "Fixed", IDENTITY)
    pair("revolute", "Revolute", at(degrees=30), AngleMin=-45, AngleMax=60)
    pair("revolute-reversed", "Revolute", at(degrees=30) * REVERSED, AngleMin=-45, AngleMax=60)
    pair("revolute-one-limit", "Revolute", at(degrees=30), AngleMax=60)
    pair("slider", "Slider", at(z=6), LengthMin=-10, LengthMax=25)
    pair("slider-reversed", "Slider", at(z=6) * REVERSED, LengthMin=-10, LengthMax=25)
    pair("cylindrical", "Cylindrical", at(z=6, degrees=20),
         AngleMin=-45, AngleMax=60, LengthMin=-10, LengthMax=25)
    pair("ball", "Ball", at(axis=(1, 1, 0), degrees=35))
    pair("parallel", "Parallel", at(4, 5, 6, degrees=50))
    pair("perpendicular", "Perpendicular",
         at(4, 5, 6, degrees=50) * at(axis=(1, 0, 0), degrees=90) * at(degrees=15))
    pair("angle", "Angle",
         at(4, 5, 6, degrees=50) * at(axis=(1, 0, 0), degrees=40) * at(degrees=15), Angle=40)
    top = at(5, 5, 5)
    distance("distance-faces", ("Box", "Box"), ("Face6", "Face5"), 7,
             motion=at(3, 4, 7, degrees=25))
    distance("distance-corner-face", ("Box", "Box"), ("Face6", "Vertex1"), 7,
             frame_b=at(0, 0, 5), motion=at(3, 4, 7) * at(axis=(1, 1, 0), degrees=35))
    distance("distance-corners", ("Box", "Box"), ("Vertex1", "Vertex1"), 0,
             frame_b=top, motion=at(axis=(1, 1, 0), degrees=35))
    distance("distance-axes", ("Cylinder", "Cylinder"), ("Face1", "Face1"), 6,
             motion=at(14, 0, 3, degrees=25))
    wheels("gears", "Gears", (10, 20), False)
    wheels("gears-reversed", "Gears", (10, 20), True)
    wheels("belt", "Belt", (6, 12), False)
    turning_and_sliding("rack-pinion", "RackPinion", 8, at(0, 8, 2, (0, 1, 0), 90))
    turning_and_sliding("screw", "Screw", 3, IDENTITY)
    sub_assembly("sub-assembly")
    attached("attached")
    print("FIXTURES WRITTEN")


try:
    main()
except Exception:
    traceback.print_exc()
    print("FIXTURES FAILED")
    sys.stdout.flush()
