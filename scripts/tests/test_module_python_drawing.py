"""examples/module-python-drawing: the sketches of a design as an SVG that is true to scale."""
import json
import math
import re
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ElementTree
from pathlib import Path

from module_python_support import (
    DRAWING, EXAMPLES, SKETCH_STEP, damaged, handover, history_of, load, run_module, sketch_of)

SVG = "{http://www.w3.org/2000/svg}"
LINE = {"id": "line", "kind": "line", "construction": False, "start": [0, 0], "end": [40, 0]}


@unittest.skipUnless(sys.version_info >= (3, 8), "skipped: this test needs Python 3.8 or newer")
class ModulePythonDrawing(unittest.TestCase):
    def draw(self, history):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.svg"
            code, reply, errors = run_module(DRAWING, "write", str(handover(tmp, history)), "--out", str(out), "--json")
            self.assertEqual((code, errors), (0, ""), reply)
            return reply, out.read_text(encoding="utf-8")

    def draw_example(self, name):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.svg"
            code, reply, errors = run_module(DRAWING, "write", str(EXAMPLES / name), "--out", str(out), "--json")
            self.assertEqual((code, errors), (0, ""), reply)
            return reply, out.read_text(encoding="utf-8")

    def texts(self, svg):
        return ["".join(node.itertext()) for node in ElementTree.fromstring(svg).iter(SVG + "text")]

    def assertPoint(self, found, expected):
        self.assertAlmostEqual(found[0], expected[0], places=9)
        self.assertAlmostEqual(found[1], expected[1], places=9)

    def test_info_names_the_module_as_dutchman_requires(self):
        code, info, _ = run_module(DRAWING, "info", "--json")
        self.assertEqual(code, 0)
        self.assertEqual(info["schema"], "dutchman.module-info/1")
        self.assertEqual(info["name"], DRAWING.name[len("dutchman-"):])
        self.assertEqual(info["writes"], ["svg"])
        self.assertNotIn("assemblies", info)

    # The points.

    def test_points_of_an_arc(self):
        module = load(DRAWING)
        shape = module.read_shape({"kind": "arc", "center": [10, 5], "radius": 4, "from": 0, "to": math.pi / 2})
        self.assertPoint(module.point_at(shape, 0), (14, 5))
        self.assertPoint(module.point_at(shape, math.pi / 3), (12, 5 + 2 * math.sqrt(3)))
        self.assertPoint(module.point_at(shape, math.pi / 2), (10, 9))
        # Counterclockwise is sweep flag 0 where y counts downward, and backward it is 1.
        paths = module.trace(shape, 0, math.pi / 2, False, module.Budget())
        self.assertEqual(module.path_data(paths), "M14 -5A4 4 0 0 0 10 -9")
        paths = module.trace(shape, 0, math.pi / 2, True, module.Budget())
        self.assertEqual(module.path_data(paths), "M10 -9A4 4 0 0 1 14 -5")

    def test_points_of_an_ellipse_use_its_own_parameter(self):
        module = load(DRAWING)
        shape = module.read_shape({"kind": "ellipse", "center": [0, 0], "major_angle": math.pi / 2,
                                   "major_radius": 5, "minor_radius": 3})
        self.assertPoint(module.point_at(shape, 0), (0, 5))
        self.assertPoint(module.point_at(shape, math.pi / 2), (-3, 0))
        self.assertPoint(module.point_at(shape, math.pi / 4), (-3 / math.sqrt(2), 5 / math.sqrt(2)))
        paths = module.trace(shape, shape["first"], shape["last"], False, module.Budget())
        self.assertEqual(module.path_data(paths), "M0 -5A5 3 -90 0 0 -3 0A5 3 -90 0 0 0 5A5 3 -90 0 0 3 0A5 3 -90 0 0 0 -5")
        for found, expected in zip(module.bounds(module.reach(shape, paths)), (-3, -5, 3, 5)):
            self.assertAlmostEqual(found, expected, places=9)

    def test_points_of_a_rational_spline(self):
        module = load(DRAWING)
        weight = math.sqrt(0.5)
        shape = module.read_shape({"kind": "spline", "degree": 2, "knots": [0, 0, 0, 1, 1, 1], "periodic": False,
                                   "poles": [[1, 0], [1, 1], [0, 1]], "weights": [1, weight, 1]})
        self.assertPoint(module.point_at(shape, 0), (1, 0))
        self.assertPoint(module.point_at(shape, 0.25), (
            (9 + 6 * weight) / (10 + 6 * weight), (1 + 6 * weight) / (10 + 6 * weight)))
        self.assertPoint(module.point_at(shape, 0.5), (weight, weight))
        self.assertPoint(module.point_at(shape, 1), (0, 1))
        # This spline is a quarter of a circle, so every point is 1 from the center.
        line, = module.flatten(shape, 0, 1, module.Budget())
        for point in line:
            self.assertAlmostEqual(math.hypot(*point), 1, places=9)
        for a, b in zip(line, line[1:]):
            self.assertGreater(math.hypot(*module.middle(a, b)), 1 - module.TOLERANCE)

    def test_points_of_a_plain_spline_with_an_inner_knot(self):
        module = load(DRAWING)
        shape = module.read_shape({"kind": "spline", "degree": 2, "knots": [0, 0, 0, 0.5, 1, 1, 1],
                                   "poles": [[0, 0], [0, 2], [2, 2], [2, 0]], "periodic": False})
        self.assertPoint(module.point_at(shape, 0.5), (1, 2))
        self.assertPoint(module.point_at(shape, 0.25), (0.25, 1.5))
        self.assertPoint(module.point_at(shape, 1), (2, 0))

    # The drawing.

    def test_the_first_example_is_drawn_with_its_areas(self):
        reply, svg = self.draw_example("freecad-pad-pocket-fillet")
        root = ElementTree.fromstring(svg)
        self.assertEqual(root.get("viewBox"), "0 0 {} {}".format(root.get("width")[:-2], root.get("height")[:-2]))
        self.assertTrue(root.get("width").endswith("mm"))
        self.assertIn("PadSketch", self.texts(svg))
        self.assertIn("PocketSketch", self.texts(svg))
        curves = [node.get("d") for node in root.iter(SVG + "path") if node.get("class") == "curve"]
        circle = "M15 -8A3 3 0 0 0 12 -11A3 3 0 0 0 9 -8A3 3 0 0 0 12 -5A3 3 0 0 0 15 -8"
        self.assertEqual(curves, ["M0 0L24 0", "M24 0L24 -16", "M24 -16L0 -16", "M0 -16L0 0", circle])
        areas = [node.get("d") for node in root.iter(SVG + "path") if node.get("class") == "area"]
        self.assertEqual(areas, ["M0 0L24 0L24 -16L0 -16L0 0Z", circle + "Z"])
        # A sketch is only moved on the page, never scaled.
        moves = [node.get("transform") for node in root.iter(SVG + "g") if node.get("class") == "sketch"]
        self.assertEqual(len(moves), 2)
        for move in moves:
            self.assertRegex(move, r"^translate\([-0-9.]+ [-0-9.]+\)$")
        self.assertEqual([step["outcome"] for step in reply["steps"]],
                         ["mapped", "dropped", "mapped", "dropped", "dropped"])
        self.assertEqual(reply["history"], "partly")

    def test_holes_are_walked_the_other_way(self):
        _, svg = self.draw_example("inventor-parameters")
        area, = [node.get("d") for node in ElementTree.fromstring(svg).iter(SVG + "path") if node.get("class") == "area"]
        self.assertTrue(area.startswith("M0 0L40 0L40 -25L0 -25L0 0ZM23 -12.5A3 3 0 0 1 "), area)
        self.assertEqual(area.count("Z"), 3)

    def test_dimensions_have_their_value_and_parameter(self):
        _, svg = self.draw_example("inventor-parameters")
        shown = " | ".join(self.texts(svg))
        for label in ("d0 = 40 mm", "d1 = 25 mm", "d2 = 20 mm", "d3 = \u00d86 mm", "d4 = \u00d812 mm"):
            self.assertIn(label, shown)
        self.assertEqual(svg.count('class="dimension"'), 5)

    def test_dimensions_do_not_cover_each_other(self):
        for name in ("freecad-pad-pocket-fillet", "inventor-parameters"):
            module = load(DRAWING)
            kept = []

            class Kept(module.Placed):
                def __init__(self, *args):
                    super().__init__(*args)
                    self.places = []
                    kept.append(self)

                def add(self, place):
                    super().add(place)
                    self.places.append(place)

            module.Placed = Kept
            with tempfile.TemporaryDirectory() as tmp:
                module.write([str(EXAMPLES / name), "--out", str(Path(tmp) / "out.svg")])
            self.assertGreater(sum(len(placed.places) for placed in kept), 2)
            for placed in kept:
                for one in placed.places:
                    for other in placed.places:
                        if one is not other:
                            self.assertFalse(module.overlap(one["box"], other["box"]), (one["label"], other["label"]))
                            self.assertFalse([line for line in one["lines"] if module.clip(*line, other["box"])],
                                             (one["label"], other["label"]))

    def test_an_angle_is_drawn_as_an_arc_in_degrees(self):
        curves = [{"id": "a", "kind": "line", "construction": False, "start": [0, 0], "end": [40, 0]},
                  {"id": "b", "kind": "line", "construction": False, "start": [0, 0], "end": [30, 30]}]
        constraint = {"id": "c", "kind": "angle", "on": [{"curve": "a"}, {"curve": "b"}], "drives": False,
                      "value": {"value": math.pi / 4, "unit": "rad", "parameter": "p", "factor": 0.5}}
        history = history_of([SKETCH_STEP], [sketch_of(curves, [constraint])],
                             parameters=[{"id": "p", "name": "Slope", "value": math.pi / 2, "unit": "rad"}])
        reply, svg = self.draw(history)
        self.assertIn("(0.5 \u00d7 Slope = 45\u00b0)", self.texts(svg))
        thin, = [node.get("d") for node in ElementTree.fromstring(svg).iter(SVG + "path") if node.get("class") == "thin"]
        self.assertRegex(thin, r"A([0-9.]+) \1 0 0 0 ")
        self.assertEqual(reply["steps"], [{"id": "s-step", "outcome": "mapped"}])
        self.assertEqual(reply["history"], "kept")

    def test_a_dimension_that_does_not_fit_the_geometry_only_points_at_it(self):
        constraint = {"id": "c", "kind": "length", "on": [{"curve": "line"}], "value": {"value": 50, "unit": "mm"}}
        _, svg = self.draw(history_of([SKETCH_STEP], [sketch_of([LINE], [constraint])]))
        self.assertIn("length 50 mm", self.texts(svg))
        constraint["value"]["value"] = 40
        _, svg = self.draw(history_of([SKETCH_STEP], [sketch_of([LINE], [constraint])]))
        self.assertIn("40 mm", self.texts(svg))

    def test_construction_is_dashed_and_what_is_not_drawn_is_named(self):
        curves = [dict(LINE, construction=True),
                  {"id": "lost", "kind": "unread", "construction": False, "source_kind": "offset_curve"},
                  {"id": "new", "kind": "clothoid", "construction": False},
                  {"id": "bow", "kind": "parabola", "construction": False, "vertex": [0, 0], "axis_angle": 0,
                   "focal_length": 1, "from": -1, "to": 1},
                  {"id": "knots", "kind": "spline", "construction": False, "degree": 2, "knots": [0, 1],
                   "poles": [[0, 0], [1, 1], [2, 0]], "periodic": False}]
        reply, svg = self.draw(history_of([SKETCH_STEP], [sketch_of(curves)]))
        dashed, = [node for node in ElementTree.fromstring(svg).iter(SVG + "path") if node.get("class") == "construction"]
        self.assertTrue(dashed.get("stroke-dasharray"))
        message = " ".join(note["message"] for note in reply["notes"])
        self.assertIn("Curve 2 (lost) isn't drawn: Dutchman could not read it (the file calls it offset_curve).", message)
        self.assertIn("Curve 3 (new) isn't drawn: this module doesn't know the kind clothoid.", message)
        self.assertIn("Curve 4 (bow) isn't drawn: it is a parabola", message)
        self.assertIn("Curve 5 (knots) isn't drawn: its numbers of poles and knots don't fit its degree.", message)
        self.assertIn("(lost)", " ".join(self.texts(svg)))
        self.assertEqual(reply["steps"][0]["outcome"], "dropped")

    def test_an_open_boundary_is_not_filled(self):
        piece = {"curve": "line", "from": 0, "to": 1, "reversed": False, "start": [0, 0], "end": [40, 0]}
        step = {"id": "e", "name": "Pad", "operation": {"kind": "extrude", "profile": {
            "kind": "boundaries", "sketch": "s", "whole_sketch": True, "boundaries": [[piece]]}}}
        reply, svg = self.draw(history_of([SKETCH_STEP, step], [sketch_of([LINE])]))
        self.assertNotIn('class="area"', svg)
        self.assertIn("a boundary isn't closed", reply["notes"][0]["message"])

    def test_a_boundary_past_the_end_of_an_arc_is_not_filled(self):
        module = load(DRAWING)
        shapes = {"arc": module.read_shape({"kind": "arc", "center": [0, 0], "radius": 10, "from": 0, "to": math.pi}),
                  "base": module.read_shape({"kind": "line", "start": [-10, 0], "end": [10, 0]}),
                  "low": module.read_shape({"kind": "line", "start": [0, -10], "end": [10, 0]})}
        base = {"curve": "base", "from": 0, "to": 1, "reversed": False}
        # The same piece, also when its range is a whole turn further on.
        for turn in (0, 2 * math.pi):
            arc = {"curve": "arc", "from": turn, "to": turn + math.pi, "reversed": False}
            path = module.boundary_path([arc, base], shapes, module.Budget())
            self.assertEqual(module.path_data([path]), "M10 0A10 10 0 0 0 0 -10A10 10 0 0 0 -10 0L10 0")
        long = {"curve": "arc", "from": 0, "to": 1.5 * math.pi, "reversed": False}
        with self.assertRaisesRegex(module.NotDrawn, "past the end of a curve"):
            module.boundary_path([long, dict(base, curve="low")], shapes, module.Budget())

    def test_a_suppressed_step_says_so_at_its_area(self):
        curves = [dict(LINE, id="a"), dict(LINE, id="b", start=[40, 0], end=[0, 30]),
                  dict(LINE, id="c", start=[0, 30], end=[0, 0])]
        pieces = [{"curve": name, "from": 0, "to": 1, "reversed": False} for name in "abc"]
        step = {"id": "e", "name": "Pad", "suppressed": True, "operation": {"kind": "extrude", "profile": {
            "kind": "areas", "sketch": "s", "areas": [{"outer": pieces, "holes": []}]}}}
        _, svg = self.draw(history_of([SKETCH_STEP, step], [sketch_of(curves)]))
        area, = [node for node in ElementTree.fromstring(svg).iter(SVG + "path") if node.get("class") == "area"]
        self.assertEqual(area.get("d"), "M0 0L40 0L0 -30L0 0Z")
        self.assertEqual("".join(area.itertext()), "Filled by Pad (suppressed)")

    def test_a_constraint_that_is_not_read_is_counted(self):
        constraints = [{"id": "c", "kind": "unread", "on": [], "source_kind": "odd"}, {"id": "d", "kind": "equal", "on": []}]
        reply, svg = self.draw(history_of([SKETCH_STEP], [sketch_of([LINE], constraints)]))
        shown = " ".join(self.texts(svg))
        self.assertIn("1 constraint is not shown, because Dutchman could not read it.", shown)
        self.assertIn("1 other constraint is not shown.", shown)
        self.assertEqual(reply["steps"][0]["outcome"], "mapped")

    def test_a_dimension_keeps_off_the_curves_until_the_looks_run_out(self):
        module = load(DRAWING)
        budget = module.Budget()
        placed = module.Placed(1.0, (0, 0, 10, 10), [((0, 5), (10, 5))], budget)
        on, off = ({"box": box, "lines": [], "mains": []} for box in ((4, 4, 6, 6), (4, 7, 6, 8)))
        self.assertIs(module.first_free(iter([on, off]), placed), off)
        self.assertIs(module.first_free(iter([on]), placed), on)
        budget.looks = module.MAX_LOOKS + 1
        self.assertIs(module.first_free(iter([on, off]), placed), on)
        placed.add(on)
        self.assertIs(module.first_free(iter([on, off]), placed), off)
        self.assertIsNone(module.first_free(iter([on]), placed))

    # What a file can hold.

    def test_text_from_the_file_is_escaped(self):
        name = "<script>alert('1')</script>&\ud800\u202e\u0007"
        reply, svg = self.draw(history_of([SKETCH_STEP], [sketch_of([LINE], name=name)]))
        self.assertNotIn("<script", svg)
        self.assertIn("<script>alert('1')</script>&\ufffd\ufffd\ufffd", "".join(self.texts(svg)))
        self.assertEqual(reply["steps"][0]["outcome"], "mapped")

    def test_a_design_without_sketches_still_gives_a_file(self):
        reply, svg = self.draw(history_of(state="none", reason="the file holds no feature history"))
        self.assertIn("This design has no flat sketch.", self.texts(svg))
        self.assertEqual((reply["history"], reply["steps"]), ("none", []))

    def test_limits_are_said_and_not_passed(self):
        module = load(DRAWING)
        module.MAX_SKETCHES, module.MAX_CURVES = 2, 3
        sketches = [sketch_of([LINE, dict(LINE, id="other")], id="s%d" % number) for number in range(4)]
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.svg"
            reply = module.write([str(handover(tmp, history_of([SKETCH_STEP], sketches))), "--out", str(out)])
            svg = out.read_text(encoding="utf-8")
        self.assertEqual(svg.count('class="curve"'), 3)
        messages = [note["message"] for note in reply["notes"]]
        self.assertIn("2 more sketches aren't in this drawing: it holds at most 2.", messages)
        self.assertIn("S: 1 curve is left out: a drawing holds at most 3 curves.", messages)

    def test_a_damaged_history_never_ends_in_a_traceback(self):
        module = load(DRAWING)
        history = json.loads((EXAMPLES / "freecad-pad-pocket-fillet/history.json").read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.svg"
            # Many cases give the same drawing, and one look at it is enough.
            seen = set()
            for path, broken, copy in damaged(history):
                with self.subTest(path=path, broken=broken):
                    try:
                        module.write([str(handover(tmp, copy)), "--out", str(out)])
                    except module.Failure:
                        self.assertEqual(path, ("schema",))
                    else:
                        svg = out.read_text(encoding="utf-8")
                        if svg not in seen:
                            ElementTree.fromstring(svg.encode("utf-8"))
                            seen.add(svg)

    def test_a_newer_schema_and_a_path_are_refused_with_a_message(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out.svg"
            newer = handover(tmp, {"schema": "dutchman.history/2"}, "newer")
            outside = handover(tmp, history_of(), "outside", history="../history.json")
            for folder in (newer, outside, Path(tmp) / "nothing"):
                code, reply, errors = run_module(DRAWING, "write", str(folder), "--out", str(out), "--json")
                self.assertNotEqual(code, 0)
                self.assertFalse(reply["ok"])
                self.assertTrue(reply["message"])
                # The path is there once, and not again in the text of the system's own error.
                self.assertLessEqual(reply["message"].count(tmp), 1)
                self.assertEqual(errors, "")
            self.assertFalse(out.exists())

    def test_the_numbers_are_plain(self):
        _, svg = self.draw_example("inventor-parameters")
        self.assertFalse(re.search(r"\b(nan|inf)\b", svg))


if __name__ == "__main__":
    unittest.main()
