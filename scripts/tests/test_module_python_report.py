"""examples/module-python-report: a design explained on one HTML page."""
import html
import json
import math
import re
import sys
import tempfile
import unittest
from html.parser import HTMLParser
from pathlib import Path

from module_python_support import (
    DRAWING, EXAMPLES, REPORT, SKETCH_STEP, damaged, handover, history_of, load, run_module, sketch_of)

LINE = {"id": "line", "kind": "line", "construction": False, "start": [0, 0], "end": [40, 0]}
VOID = {"meta", "br", "hr", "img", "input", "link"}


class Page(HTMLParser):
    """Checks that the elements close in order, and collects names, links, and text."""

    def __init__(self, text):
        super().__init__()
        self.open, self.tags, self.links, self.ids, self.problems, self.words = [], set(), [], set(), [], []
        self.feed(text)
        self.close()

    def handle_starttag(self, tag, attrs):
        self.tags.add(tag)
        for name, value in attrs:
            if name in ("href", "src", "action", "data"):
                self.links.append(value)
            elif name == "id":
                if value in self.ids:
                    self.problems.append("id twice: " + value)
                self.ids.add(value)
            elif name.startswith("on"):
                self.problems.append("script in " + tag)
        if tag not in VOID:
            self.open.append(tag)

    def handle_startendtag(self, tag, attrs):
        self.tags.add(tag)

    def handle_endtag(self, tag):
        if not self.open or self.open.pop() != tag:
            self.problems.append("closes out of order: " + tag)

    def handle_data(self, data):
        self.words.append(data)

    @property
    def text(self):
        return "\n".join(self.words)


@unittest.skipUnless(sys.version_info >= (3, 8), "skipped: this test needs Python 3.8 or newer")
class ModulePythonReport(unittest.TestCase):
    def report(self, folder):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.html"
            code, reply, errors = run_module(REPORT, "write", str(folder), "--out", str(out), "--json")
            self.assertEqual((code, errors), (0, ""), reply)
            source = out.read_text(encoding="utf-8")
        return reply, source, self.check(source)

    def report_history(self, history):
        with tempfile.TemporaryDirectory() as tmp:
            return self.report(handover(tmp, history))

    def check(self, source):
        page = Page(source)
        self.assertEqual((page.problems, page.open), ([], []))
        self.assertNotIn("script", page.tags)
        self.assertNotIn("://", source)
        for link in page.links:
            self.assertTrue(link.startswith("#") and link[1:] in page.ids, link)
        return page

    def test_info_says_that_it_takes_assemblies(self):
        code, info, _ = run_module(REPORT, "info", "--json")
        self.assertEqual(code, 0)
        self.assertEqual(info["name"], REPORT.name[len("dutchman-"):])
        self.assertEqual(info["writes"], ["html"])
        self.assertIs(info["assemblies"], True)

    def test_the_geometry_is_the_same_text_in_both_examples(self):
        parts = []
        for path in (DRAWING, REPORT):
            text = path.read_text(encoding="utf-8")
            self.assertEqual((text.count("# Shared: begin."), text.count("# Shared: end.")), (1, 1))
            parts.append(text[text.index("# Shared: begin."):text.index("# Shared: end.")])
        self.assertEqual(parts[0], parts[1])

    def test_every_step_of_the_first_example_is_in_plain_words(self):
        reply, source, page = self.report(EXAMPLES / "freecad-pad-pocket-fillet")
        text = page.text
        for sentence in (
            "It is a flat sketch with 4 lines and 4 points.",
            "It extrudes 1 closed boundary of the sketch \u201cPadSketch\u201d by 10 mm.",
            "It makes a new body.",
            "It extrudes the sketch \u201cPocketSketch\u201d by 6 mm.",
            "It cuts its material from bodies that the file doesn't state.",
            "It rounds 1 picked edge with a radius of 1 mm.",
        ):
            self.assertIn(sentence, text)
        places = [source.index(title) for title in
                  ("1. PadSketch", "2. Pad <", "3. PocketSketch", "4. Pocket <", "5. Fillet")]
        self.assertEqual(places, sorted(places))
        # A picture for each sketch, and one for each extrude with the area it fills.
        self.assertEqual((source.count("<svg "), source.count('class="area"')), (4, 2))
        # A note is at its step.
        # The current export has a design-wide binding note, not a Pad expression note.
        self.assertIn("part identities and colors are not bound to those rows", page.text)
        self.assertIn("Notes about the design as a whole", text)
        self.assertEqual(reply["history"], "kept")
        self.assertEqual({step["outcome"] for step in reply["steps"]}, {"mapped"})

    def test_parameters_show_what_they_read(self):
        _, _, page = self.report(EXAMPLES / "inventor-parameters")
        rows = "\n".join(page.words)
        self.assertIn("Width / 2 + 5 mm", rows)
        self.assertIn("It extrudes 1 area of the sketch \u201cSketch1\u201d by 30 mm.", rows)

    def test_an_assembly_has_its_parts_joints_and_sections(self):
        reply, source, page = self.report(EXAMPLES / "assembly-two-parts")
        self.assertIn('<a href="#part-1">block</a></td><td>part</td><td>2</td><td>2</td>', source)
        self.assertIn('<a href="#part-2">bracket</a></td><td>part</td><td>1</td><td>1</td>', source)
        self.assertTrue({"top", "part-1", "part-2"} <= page.ids)
        text = page.text
        self.assertIn("handing an OpenSCAD script to a module is not supported yet.", text)
        self.assertIn("Not placed: cover.ipt: not found at its stored path or in the project folder", text)
        self.assertIn("It joins \u201cblock:1\u201d and \u201cblock:2\u201d.", text)
        self.assertIn("Its axis runs through (30, 0, 0) along (0, 0, 1) on the first part, and through (30, 0, 0) "
                      "along (0, 0, -1) on the second.", text)
        self.assertIn("Now it is turned by 0\u00b0.", text)
        self.assertIn("It can turn from -28.6479\u00b0 to 85.9437\u00b0.", text)
        self.assertIn("Dutchman can't describe this joint: joints of its kind aren't described yet", text)
        # The assembly now has a mapped operation and an unread assembly hole.
        self.assertEqual(reply["history"], "partly")
        self.assertEqual([row["outcome"] for row in reply["steps"]], ["mapped", "dropped"])
        self.assertIn("a hole through several parts", reply["steps"][1]["reason"])

    def test_parts_of_a_sub_assembly_are_counted_in_the_whole_design(self):
        empty = history_of(state="none", reason="no history")

        def assembly(used, kind, name):
            return {"schema": "dutchman.assembly/1", "name": "a", "joint_list": [], "held": [],
                    "parts": [{"id": "part-1", "name": name, "kind": kind, "state": "handed_over",
                               "folder": "parts/part-1"}],
                    "instances": [{"id": "instance-%d" % number, "name": None, "part": "part-1", "state": "placed"}
                                  for number in range(used)]}

        with tempfile.TemporaryDirectory() as tmp:
            top = handover(tmp, empty, "top", assembly="assembly.json")
            middle = handover(tmp, empty, "top/parts/part-1", assembly="assembly.json")
            handover(tmp, history_of([SKETCH_STEP], [sketch_of([LINE])]), "top/parts/part-1/parts/part-1")
            (top / "assembly.json").write_text(json.dumps(assembly(2, "assembly", "Hinge")))
            (middle / "assembly.json").write_text(json.dumps(assembly(3, "part", "Screw")))
            reply, _, page = self.report(top)
        self.assertIn("Used 6 times in the whole design.", page.text)
        self.assertIn("The report also describes 1 step of the parts, 0 of them only with a reason.",
                      [note["message"] for note in reply["notes"]])

    def test_a_part_folder_that_is_missing_or_outside_is_said(self):
        parts = [{"id": "p%d" % number, "name": "P%d" % number, "kind": "part", "state": "handed_over", "folder": folder}
                 for number, folder in enumerate(["parts/gone", "../outside", "/etc", None, ["x"]])]
        with tempfile.TemporaryDirectory() as tmp:
            handover(tmp, history_of(), "outside", name="secret")
            top = handover(tmp, history_of(), "top", assembly="assembly.json")
            (top / "assembly.json").write_text(json.dumps({"schema": "dutchman.assembly/1", "parts": parts}))
            _, source, page = self.report(top)
            self.assertNotIn(tmp, source)
        self.assertNotIn("secret", source)
        self.assertEqual(page.text.count("the assembly doesn't name a folder for this part"), 6)
        self.assertIn("Its folder can't be read", page.text)

    def test_unread_and_unknown_steps_stay_in_the_list_with_a_reason(self):
        steps = [{"id": "a", "name": "Loft", "suppressed": None, "rolled_back": False,
                  "operation": {"kind": "unread", "reason": "Its seam isn't read yet."}},
                 {"id": "b", "name": "Twist", "operation": {"kind": "twist_from_the_future"}},
                 {"id": "c", "name": "Nothing"},
                 {"id": "d", "name": None, "operation": {"kind": "sphere", "radius": None}}]
        reply, _, page = self.report_history(history_of(steps, state="partial"))
        self.assertIn("Its seam isn't read yet.", page.text)
        self.assertIn("This module doesn't know the step kind \u201ctwist_from_the_future\u201d.", page.text)
        self.assertIn("It makes a sphere with a radius of a size that isn't stated.", page.text)
        self.assertIn("The file doesn't say whether it is suppressed.", page.text)
        self.assertEqual([step["outcome"] for step in reply["steps"]], ["dropped", "dropped", "dropped", "mapped"])
        self.assertEqual(reply["steps"][0]["reason"], "Its seam isn't read yet.")
        self.assertEqual(reply["history"], "partly")

    def test_what_a_step_leaves_open_is_named(self):
        module = load(REPORT)
        self.assertEqual(module.open_words({
            "kind": "sweep", "twist": None, "end_scale": None, "orientation": {"kind": "not_stated"},
            "path": {"kind": "curves", "sketch": "s", "curves": ["a"], "path_direction": "not_stated"},
            "from_the_future": {"kind": "not_described"}, "solid": True, "source_options": ["keep_profile"],
            "section": {"kind": "circle", "diameter": {"value": 2, "unit": "mm"}, "center": "not_stated"}}), [
                "Not stated in the file, or not described: twist; end scale; path, path direction; "
                "from the future; section, center.",
                "The source also has settings here that this report only names: keep_profile."])
        self.assertEqual(module.open_words({"kind": "extrude", "direction": None, "effect": {"result": "not_stated"}}), [])
        many = module.open_words({"kind": "x", "fields": [{"a": None} for _ in range(200)]})
        self.assertEqual(many[1], "There are more such fields than the {} named here.".format(module.MAX_SIZES))

    def test_directions_and_places_of_a_step_are_said(self):
        module = load(REPORT)
        names = module.Names(history_of())

        def mm(value):
            return {"value": value, "unit": "mm"}

        def said(**operation):
            return " ".join(module.STEP_WORDS[operation["kind"]](operation, names))

        frame = {"origin": [1, 2, 3], "x_axis": [0, 1, 0], "y_axis": [0, 0, 1], "normal": [1, 0, 0]}
        self.assertIn("Its position is (1, 2, 3), and its axis runs along (1, 0, 0).",
                      said(kind="cylinder", radius=mm(2), height=mm(5), frame=frame))
        self.assertIn("Its sides run along (0, 1, 0), (0, 0, 1), and (1, 0, 0).",
                      said(kind="box", size=[mm(1), mm(2), mm(3)], frame=frame))
        self.assertIn("Its position is (1, 2, 3). ", said(kind="sphere", center=[1, 2, 3], radius=mm(2)))
        self.assertIn("They are drilled along (0, 0, -1).", said(kind="hole", diameter=mm(3), places=[
            {"at": [0, 0, 0], "direction": [0, 0, -1]}, {"at": [9, 0, 0], "direction": [0, 0, -1]}]))
        self.assertIn("Its section narrows by 5\u00b0 on the way of 7 mm.", said(
            kind="extrude", first={"kind": "distance", "distance": mm(7),
                                   "taper": {"value": -math.radians(5), "unit": "rad"}}))
        self.assertIn("The source leaves out 2 instances, by the steps from the original: (1, 0) and (2, 1).", said(
            kind="pattern", layout={"kind": "linear", "runs": [], "skipped": [[1, 0], [2, 1]]}))
        self.assertIn("lands there: (4, 0, 0).", said(kind="pattern", layout={"kind": "points", "at": [[4, 0, 0]]}))
        self.assertIn("a radius that changes along the edges: 2 mm at 0% of the whole chain of edges and 5 mm at 100% "
                      "of the whole chain of edges, in a straight blend", said(kind="variable_fillet", sets=[{"size": {
                          "kind": "variable", "between": "linear", "stations": [
                              {"at": {"along": "chain", "fraction": 0}, "radius": mm(2)},
                              {"at": {"along": "chain", "fraction": 1}, "radius": mm(5)}]}}]))
        self.assertIn("The design states no K-factor for it", said(kind="sheet_edge_flange", bend_radius=mm(1)))

    def test_a_sketch_step_without_its_sketch_is_dropped(self):
        reply, _, page = self.report_history(history_of([SKETCH_STEP]))
        self.assertEqual(reply["steps"], [{"id": "s-step", "outcome": "dropped",
                                           "reason": "It is a flat sketch, but the history doesn't hold it."}])
        self.assertIn("the history doesn't hold it", page.text)

    def test_a_turned_part_and_a_part_fixed_further_down_are_said(self):
        module = load(REPORT)
        placement = {"origin": [5, 0, 0], "x_axis": [0, 1, 0], "y_axis": [-1, 0, 0], "z_axis": [0, 0, 1]}
        self.assertEqual(module.place_words({"state": "placed", "placement": placement}),
                         "(5, 0, 0), turned: its x axis points along (0, 1, 0), y along (-1, 0, 0), and z along (0, 0, 1)")
        assembly = {"schema": "dutchman.assembly/1", "parts": [], "held": [["i", "deep"]],
                    "instances": [{"id": "i", "name": "Hinge", "part": "p", "state": "placed", "placement": placement}]}
        with tempfile.TemporaryDirectory() as tmp:
            top = handover(tmp, history_of(), "top", assembly="assembly.json")
            (top / "assembly.json").write_text(json.dumps(assembly))
            _, _, page = self.report(top)
        self.assertIn("Also fixed in place, inside a sub-assembly: \u201cHinge / deep\u201d.", page.text)

    def test_colors_and_sheet_rules_are_in_the_tables(self):
        body = {"id": "b", "name": "Lid", "kind": "solid", "color": {"rgb": [1, 0.5, 0], "opacity": 0.25},
                "face_colors": [{}]}
        rule = {"id": "r", "name": "Steel", "thickness": {"value": 2, "unit": "mm"}, "k_factor": None,
                "bend_radius": {"value": 3, "unit": "mm"}, "bend_radius_side": "not_stated",
                "bend_allowance": "not_described", "source_options": ["miter_gap"],
                "relief": {"shape": "obround", "width": None, "width_in_thicknesses": 1.5, "depth": None}}
        _, _, page = self.report_history(history_of(bodies=[body], sheet_rules=[rule]))
        for text in ("#ff8000, 25% opaque, and 1 face of another color", "a table or formula that isn't described",
                     "3 mm (the file doesn't say whether inside or outside)", "miter_gap",
                     "a slot with round ends, 1.5 \u00d7 the thickness wide, a depth that isn't stated"):
            self.assertIn(text, page.text)

    def test_text_from_the_file_is_escaped_everywhere(self):
        bad = "\"><script src=x onerror='alert(1)'></script>&\ud800\u202e"
        history = history_of(
            [dict(SKETCH_STEP, name=bad), {"id": bad, "name": bad, "operation": {"kind": "unread", "reason": bad}},
             {"id": "e", "name": bad, "makes": [bad], "uses": [bad],
              "operation": {"kind": "extrude", bad: {"value": 1, "unit": bad}, "profile": {"kind": "faces", "faces": [
                  {"known": "no", "reason": bad}]}}}],
            [sketch_of([LINE, {"id": bad, "kind": bad}], [{"kind": bad}], name=bad)],
            parameters=[{"id": bad, "name": bad, "expression": bad, "value": bad, "reads": [bad]}],
            bodies=[{"id": bad, "name": bad, "kind": bad, "material": {"name": bad}}],
            notes=[{"severity": bad, "message": bad, "about": bad}, {"message": bad, "steps": [bad]}],
            source={"format": bad})
        reply, source, page = self.report_history(history)
        self.assertNotIn("<script", source)
        self.assertIn("<script src=x", page.text)
        self.assertEqual(reply["steps"][1]["id"], bad)

    def test_schema_inner_kinds_and_fields_have_words(self):
        from module_python_support import schema_vocabulary
        module = load(REPORT)
        schema = json.loads((EXAMPLES.parents[1] / "schemas/dutchman.history-1.schema.json").read_text())
        kinds, fields = schema_vocabulary(schema)
        self.assertEqual(kinds - module.KIND_WORDS.keys(), set())
        self.assertEqual(fields - module.FIELD_WORDS.keys(), set())
        for kind in kinds:
            self.assertTrue(module.KIND_WORDS[kind])
            self.assertIn(module.KIND_WORDS[kind], " ".join(module.source_words({"kind": kind})))

    def test_conics_use_the_documented_parameters(self):
        import math
        module = load(REPORT)
        parabola = module.read_shape({"kind": "parabola", "vertex": [0, 0],
            "axis_angle": 0, "focal_length": 2, "from": -4, "to": 4})
        self.assertEqual(module.point_at(parabola, 4), (2, 4))
        hyperbola = module.read_shape({"kind": "hyperbola", "center": [0, 0],
            "major_angle": 0, "major_radius": 2, "minor_radius": 3, "from": -1, "to": 1})
        self.assertEqual(module.point_at(hyperbola, 0), (2, 0))
        self.assertEqual(module.point_at(hyperbola, 1), (2 * math.cosh(1), 3 * math.sinh(1)))
        model = module.projected({"kind": "parabola", "vertex": [0, 0, 0],
            "axis": [0, 0, 1], "x_axis": [1, 0, 0], "focal_length": 2, "from": -1, "to": 1})
        self.assertEqual(module.point_at(model, 1), module.seen((2, 4, 0)))

    def test_every_kind_copes_with_missing_and_null_fields(self):
        module = load(REPORT)
        names = module.Names(history_of())
        schema = json.loads((EXAMPLES.parents[1] / "schemas/dutchman.history-1.schema.json").read_text(encoding="utf-8"))
        fields = set()
        for form in schema["$defs"]["operation"]["oneOf"]:
            fields |= set(form["properties"])
            for kind in [form["properties"]["kind"].get("const")] + form["properties"]["kind"].get("enum", []):
                if kind not in (None, "unread"):
                    self.assertIn(kind, module.STEP_WORDS)
        for kind, words in module.STEP_WORDS.items():
            for value in ("missing", None, [], {}, [None], [{}], "x", 3, True, {"kind": "x"}, {"kind": None}):
                operation = {} if value == "missing" else dict.fromkeys(fields, value)
                operation["kind"] = kind
                with self.subTest(kind=kind, value=value):
                    lines = words(operation, names)
                    self.assertTrue(lines)
                    for line in lines:
                        self.assertIsInstance(line, str)
                        self.assertNotIn("None", line)

    def test_a_damaged_history_never_ends_in_a_traceback(self):
        module = load(REPORT)
        for name in ("freecad-pad-pocket-fillet", "inventor-parameters"):
            history = json.loads((EXAMPLES / name / "history.json").read_text(encoding="utf-8"))
            with tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp) / "out.html"
                # Many cases give the same page, and one look at it is enough.
                seen = set()
                for path, broken, copy in damaged(history):
                    with self.subTest(path=path, broken=broken):
                        try:
                            module.write([str(handover(tmp, copy)), "--out", str(out)])
                        except module.Failure:
                            self.assertEqual(path, ("schema",))
                        else:
                            source = out.read_text(encoding="utf-8")
                            if source not in seen:
                                self.check(source)
                                seen.add(source)

    def test_a_damaged_assembly_never_ends_in_a_traceback(self):
        module = load(REPORT)
        assembly = json.loads((EXAMPLES / "assembly-two-parts/assembly.json").read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            top = handover(tmp, history_of(), "top", assembly="assembly.json")
            handover(tmp, history_of([SKETCH_STEP], [sketch_of([LINE])]), "top/parts/part-1")
            out, seen = Path(tmp) / "out.html", set()
            for path, broken, copy in damaged(assembly):
                (top / "assembly.json").write_text(json.dumps(copy))
                with self.subTest(path=path, broken=broken):
                    try:
                        module.write([str(top), "--out", str(out)])
                    except module.Failure:
                        self.assertEqual(path, ("schema",))
                    else:
                        source = out.read_text(encoding="utf-8")
                        if source not in seen:
                            self.check(source)
                            seen.add(source)

    def test_limits_are_said_and_not_passed(self):
        module = load(REPORT)
        module.MAX_STEPS = 1
        steps = [SKETCH_STEP, dict(SKETCH_STEP, id="second", name="Second")]
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.html"
            reply = module.write([str(handover(tmp, history_of(steps, [sketch_of([LINE])]))), "--out", str(out)])
            text = html.unescape(out.read_text(encoding="utf-8"))
        self.assertIn("Only the first 1 steps are here: a report describes at most 1.", text)
        self.assertNotIn("Second", text)
        self.assertEqual(reply["steps"][1]["outcome"], "dropped")

    def test_a_circle_of_a_3d_sketch_has_the_points_it_is_seen_at(self):
        module = load(REPORT)
        x_axis, y_axis = (0.6, 0.8, 0.0), (0.0, 0.0, 1.0)
        for axis in (module.cross3(x_axis, y_axis), module.cross3(y_axis, x_axis)):
            other = module.cross3(axis, x_axis)
            shape = module.projected({"kind": "arc", "center": [1, 2, 3], "radius": 5, "from": 0.5, "to": 2.5,
                                      "axis": list(axis), "x_axis": list(x_axis)})
            expected = [module.seen([c + 5 * (math.cos(t) * a + math.sin(t) * b)
                                     for c, a, b in zip((1, 2, 3), x_axis, other)]) for t in (0.5, 1.5, 2.5)]
            found = [module.point_at(shape, t) for t in (
                shape["first"], (shape["first"] + shape["last"]) / 2, shape["last"])]
            # Seen from behind, the same points come in the other order.
            if module.distance_between(found[0], expected[0]) > 1e-6:
                found.reverse()
            for one, two in zip(found, expected):
                self.assertAlmostEqual(one[0], two[0], places=9)
                self.assertAlmostEqual(one[1], two[1], places=9)

    def test_a_circle_seen_edge_on_is_a_line(self):
        module = load(REPORT)
        # The way the picture looks lies in the plane of this circle.
        shape = module.projected({"kind": "circle", "center": [0, 0, 0], "axis": [1, 1, 0], "radius": 2})
        self.assertEqual(shape["kind"], "line")
        self.assertAlmostEqual(module.distance_between(shape["start"], shape["end"]), 4, places=9)

    def test_a_3d_sketch_has_a_picture_and_names_what_is_not_in_it(self):
        curves = [{"id": "l", "kind": "line", "construction": False, "start": [0, 0, 0], "end": [0, 0, 10]},
                  {"id": "p", "kind": "point", "construction": False, "at": [1, 1, 1]},
                  {"id": "n", "kind": "spline", "construction": True, "degree": 1, "knots": [0, 0, 1, 1],
                   "poles": [[0, 0, 0], [10, 10, 0]], "periodic": False},
                  {"id": "u", "kind": "unread", "construction": None, "source_kind": "odd", "reason": "Too odd."},
                  {"id": "e", "kind": "ellipse", "construction": False},
                  {"id": "v", "kind": "line", "construction": False, "start": [0, 0, 0], "end": [3, -3, 3]}]
        step = {"id": "3d", "name": "Route", "suppressed": False, "rolled_back": False,
                "operation": {"kind": "sketch_3d", "sketch": "w"}}
        sketch = {"id": "w", "name": "Route", "step": "3d", "curves": curves, "constraints": []}
        reply, source, page = self.report_history(history_of([step], sketches_3d=[sketch]))
        # 10 mm upward is 10 * sqrt(2 / 3) in the picture, and x and y by 10 go 10 * sqrt(2) to the right.
        self.assertIn('<path class="curve" d="M0 0L0 -8.165"/>', source)
        self.assertIn('<path class="construction" d="M0 0L14.1421 0"/>', source)
        self.assertIn("Curve 4 (u) isn't drawn: Dutchman could not read it (the file calls it odd): Too odd.", page.text)
        self.assertIn("Curve 5 (e) isn't drawn: this module doesn't know the kind ellipse in a 3D sketch.", page.text)
        self.assertIn("Curve 6 (v) isn't drawn: it is seen end-on here", page.text)
        self.assertEqual(reply["steps"], [{"id": "3d", "outcome": "mapped"}])

    def test_a_damaged_3d_curve_is_drawn_or_refused_with_a_reason(self):
        module = load(REPORT)
        curves = [{"kind": "arc", "center": [0, 0, 0], "axis": [0, 0, 1], "x_axis": [1, 0, 0], "radius": 2, "from": 0, "to": 1},
                  {"kind": "spline", "degree": 1, "knots": [0, 0, 1, 1], "poles": [[0, 0, 0], [1, 1, 0]], "weights": [1, 2]},
                  {"kind": "line", "start": [0, 0, 0], "end": [1, 0, 0]}, {"kind": "point", "at": [0, 0, 0]}]
        for curve in curves:
            for path, broken, copy in damaged(curve):
                with self.subTest(kind=curve["kind"], path=path, broken=broken):
                    try:
                        shape = module.projected(copy)
                    except module.NotDrawn as reason:
                        self.assertTrue(str(reason))
                    else:
                        self.assertIn(shape["kind"], ("point", "line", "oval", "spline"))

    def test_the_picture_uses_the_points_of_the_curves(self):
        weight = math.sqrt(0.5)
        curves = [
            {"id": "a", "kind": "arc", "construction": False, "center": [10, 5], "radius": 4, "from": 0, "to": math.pi / 2},
            {"id": "e", "kind": "ellipse", "construction": True, "center": [0, 0], "major_angle": 0,
             "major_radius": 5, "minor_radius": 3, "from": 0, "to": math.pi / 2},
            {"id": "n", "kind": "spline", "construction": False, "degree": 2, "knots": [0, 0, 0, 1, 1, 1],
             "poles": [[1, 0], [1, 1], [0, 1]], "weights": [1, weight, 1], "periodic": False}]
        _, source, _ = self.report_history(history_of([SKETCH_STEP], [sketch_of(curves)]))
        self.assertIn('<path class="curve" d="M14 -5A4 4 0 0 0 10 -9"/>', source)
        self.assertIn('<path class="construction" d="M5 0A5 3 0 0 0 0 -3"/>', source)
        spline = re.search(r'd="M1 0(L[^"]*)"', source).group(1)
        points = [tuple(map(float, point.split())) for point in spline.split("L")[1:]]
        self.assertIn((0.7071, -0.7071), points)
        self.assertEqual(points[-1], (0.0, -1.0))


if __name__ == "__main__":
    unittest.main()
