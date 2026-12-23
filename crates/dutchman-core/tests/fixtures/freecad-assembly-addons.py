# Synthetic fixtures, authored for Dutchman using FreeCAD's public scripting API.
# Neither add-on is installed or read: the script sets the properties their files carry.
# Run: flatpak run --command=FreeCADCmd org.freecad.FreeCAD freecad-assembly-addons.py < /dev/null
# Optional output folder: DUTCHMAN_FIXTURE_OUT.
# Each file holds three parts (a plate, a pin, and a cap). The pin is used twice, and the cap
# sits in a nested sub-assembly.
import os

import FreeCAD as App

out = os.environ.get("DUTCHMAN_FIXTURE_OUT", os.path.dirname(os.path.abspath(__file__)))
os.makedirs(out, exist_ok=True)
QUARTER = App.Rotation(App.Vector(0, 0, 1), 90)


def at(x, y, z, rotation=App.Rotation()):
    return App.Placement(App.Vector(x, y, z), rotation)


def text(obj, name, value):
    obj.addProperty("App::PropertyString", name, "Assembly")
    setattr(obj, name, value)


def box(doc, name, size):
    obj = doc.addObject("Part::Box", name)
    obj.Length, obj.Width, obj.Height = size
    return obj


def link(doc, name, target, placement):
    obj = doc.addObject("App::Link", name)
    obj.LinkedObject = target
    obj.Placement = placement
    return obj


def save(doc, name):
    doc.recompute()
    path = os.path.join(out, name)
    if os.path.exists(path):
        os.remove(path)
    doc.saveAs(path)
    App.closeDocument(doc.Name)


def assembly4():
    doc = App.newDocument("Assembly4Fixture")
    library = doc.addObject("App::DocumentObjectGroup", "Parts")

    def part(name, size):
        obj = doc.addObject("App::Part", name)
        text(obj, "AssemblyType", "")
        obj.addObject(box(doc, name + "Solid", size))
        frame = doc.addObject("PartDesign::CoordinateSystem", "LCS_" + name)
        obj.addObject(frame)
        library.addObject(obj)
        obj.Visibility = False
        return obj

    plate, pin, cap = part("Plate", (40, 20, 5)), part("Pin", (4, 4, 30)), part("Cap", (6, 6, 2))

    def assembly(name):
        obj = doc.addObject("App::Part", name)
        text(obj, "AssemblyType", "Part::Link")
        frame = doc.addObject("PartDesign::CoordinateSystem", "LCS_Origin_" + name)
        obj.addObject(frame)
        obj.addObject(doc.addObject("App::DocumentObjectGroup", "Constraints_" + name))
        obj.addObject(doc.addObject("App::FeaturePython", "Variables_" + name))
        return obj, frame

    def place(holder, name, target, by, to, placement):
        obj = link(doc, name, target, placement)
        text(obj, "AssemblyType", "Part::Link")
        text(obj, "AttachedBy", "#" + by)
        text(obj, "AttachedTo", to)
        text(obj, "SolverId", "Placement::ExpressionEngine")
        obj.addProperty("App::PropertyPlacement", "AttachmentOffset", "Assembly")
        obj.AttachmentOffset = placement
        holder.addObject(obj)
        return obj

    sub, sub_frame = assembly("Lid")
    place(sub, "Cap_1", cap, "LCS_Cap", "Parent Assembly#" + sub_frame.Name, at(1, 2, 3))
    library.addObject(sub)
    sub.Visibility = False
    top, frame = assembly("Assembly")
    parent = "Parent Assembly#" + frame.Name
    place(top, "Plate_1", plate, "LCS_Plate", parent, at(0, 0, 0))
    place(top, "Pin_1", pin, "LCS_Pin", "Plate_1#LCS_Plate", at(10, 5, 5))
    # Moved by hand after it was attached: the attachment no longer gives its position.
    moved = place(top, "Pin_2", pin, "LCS_Pin", parent, at(25, 5, 5, QUARTER))
    moved.Placement = at(30, 5, 5, QUARTER)
    moved.Visibility = False
    place(top, "Lid_1", sub, sub_frame.Name, parent, at(0, 0, 35, QUARTER))
    save(doc, "freecad-assembly4.FCStd")


class Container:
    """A stand-in for a Python container; FreeCAD stores its name and no state."""

    def dumps(self):
        return None

    def loads(self, state):
        return None


def assembly3():
    doc = App.newDocument("Assembly3Fixture")

    def container(kind, name, members, shown=None):
        obj = doc.addObject(kind, name)
        obj.addExtension("App::LinkBaseExtensionPython")
        obj.addProperty("App::PropertyLinkList", "Group", "Base")
        obj.addProperty("App::PropertyBoolList", "VisibilityList", "Link")
        obj.configLinkProperty("VisibilityList", ElementList="Group")
        obj.Proxy = Container()
        obj.setLink({index: member for index, member in enumerate(members)})
        for member, visible in zip(members, shown or [True] * len(members)):
            obj.setElementVisible(member.Name, visible)
        return obj

    def constraint(name, kind):
        obj = container("App::FeaturePython", name, [])
        obj.addProperty("App::PropertyEnumeration", "Type", "Base")
        obj.Type = [kind]
        return obj

    def assembly(name, members, shown=None, constrained=()):
        constraints = container("App::FeaturePython", "Constraints_" + name, constrained)
        elements = container("App::FeaturePython", "Elements_" + name, [])
        parts = container("App::FeaturePython", "Parts_" + name, members, shown)
        obj = container("Part::FeaturePython", name, [constraints, elements, parts])
        obj.addProperty("App::PropertyEnumeration", "SolverType", "Solver")
        obj.SolverType = ["SolveSpace", "SymPy"]
        for member in members:
            member.Visibility = False
        return obj

    plate, pin, cap = box(doc, "Plate", (40, 20, 5)), box(doc, "Pin", (4, 4, 30)), box(doc, "Cap", (6, 6, 2))
    pin.Visibility = False
    cap.Placement = at(1, 2, 3)
    pins = [link(doc, "Pin_1", pin, at(10, 5, 5)), link(doc, "Pin_2", pin, at(30, 5, 5, QUARTER))]
    lid = assembly("Lid", [cap])
    lid.Placement = at(0, 0, 35, QUARTER)
    top = assembly("Assembly", [plate, *pins, lid], [True, True, False, True], [constraint("Seat", "PlaneCoincident")])
    top.Placement = at(100, 0, 0)
    save(doc, "freecad-assembly3.FCStd")


assembly4()
assembly3()
os._exit(0)
