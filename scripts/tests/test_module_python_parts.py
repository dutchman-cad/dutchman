"""examples/module-python-parts: the Python module turns an assembly into a parts list."""
from pathlib import Path
import csv
import json
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
MODULE = ROOT / "examples/module-python-parts/dutchman-parts-csv"
EXAMPLES = ROOT / "docs/examples/module-history"
EXAMPLE = EXAMPLES / "assembly-two-parts"


def part(number, name, identity=None, kind="part"):
    folder = "parts/part-%d" % number
    return {"id": "part-%d" % number, "name": name, "kind": kind, "identity": identity,
            "state": "handed_over", "folder": folder, "history_withheld": None}


def unread(number, name, reason, identity=None):
    return {"id": "part-%d" % number, "name": name, "kind": "part", "identity": identity,
            "state": "unread", "folder": None, "reason": reason}


def instance(number, of, visible=True, state="placed"):
    return {"id": "instance-%d" % number, "name": None, "part": "part-%d" % of, "visible": visible,
            "state": state, "placement": None}


def put(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value), encoding="utf-8")


def put_part(folder, bodies=(), notes=()):
    put(folder / "manifest.json", {"schema": "dutchman.handover/1", "history": "history.json"})
    put(folder / "history.json", {"schema": "dutchman.history/1", "state": "none", "steps": [],
                                  "bodies": list(bodies), "notes": list(notes)})


def put_assembly(folder, parts, instances, notes=(), steps=()):
    put(folder / "manifest.json", {"schema": "dutchman.handover/1", "kind": "assembly",
                                   "history": "history.json", "assembly": "assembly.json"})
    put(folder / "history.json", {"schema": "dutchman.history/1", "state": "partial", "bodies": [],
                                  "steps": list(steps), "notes": list(notes)})
    put(folder / "assembly.json", {"schema": "dutchman.assembly/1", "parts": parts,
                                   "instances": instances, "joint_list": []})


@unittest.skipUnless(sys.version_info >= (3, 6), "skipped: the example module needs Python 3.6 or newer")
class ModulePythonParts(unittest.TestCase):
    def run_module(self, *args):
        done = subprocess.run([sys.executable, "-I", str(MODULE), *args], stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, universal_newlines=True)
        self.assertEqual(done.stderr, "")
        return done.returncode, json.loads(done.stdout)

    def write(self, folder):
        """The reply, and the rows by their name."""
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "parts.csv"
            code, reply = self.run_module("write", str(folder), "--out", str(out), "--json")
            self.assertEqual(code, 0, reply)
            with open(str(out), newline="", encoding="utf-8") as handle:
                rows = list(csv.DictReader(handle))
        names = [row["name"] for row in rows]
        self.assertEqual(len(names), len(set(names)), names)
        return reply, {row["name"]: row for row in rows}

    def counts(self, row):
        return [int(row[column]) for column in ("instances", "hidden", "not_placed")]

    def test_info_says_that_it_takes_assemblies(self):
        code, info = self.run_module("info", "--json")
        self.assertEqual(code, 0)
        self.assertEqual(info["schema"], "dutchman.module-info/1")
        self.assertEqual(info["name"], MODULE.name[len("dutchman-"):])
        self.assertEqual(info["interface"], 1)
        self.assertEqual(info["writes"], ["csv"])
        self.assertIs(info["assemblies"], True)

    def test_the_public_example_becomes_a_parts_list(self):
        reply, rows = self.write(EXAMPLE)
        self.assertEqual(set(rows), {"block", "bracket", "cover.ipt"})
        self.assertEqual(self.counts(rows["block"]), [2, 0, 0])
        self.assertEqual(rows["block"]["state"], "handed_over")
        self.assertEqual(rows["block"]["material"], "not_stated")
        # A hidden instance is counted, and a part we can't read stays in the list.
        self.assertEqual(self.counts(rows["bracket"]), [1, 1, 0])
        self.assertEqual(rows["bracket"]["state"], "unread")
        self.assertIn("OpenSCAD", rows["bracket"]["reason"])
        # So does a file that was not found.
        self.assertEqual(self.counts(rows["cover.ipt"]), [1, 0, 1])
        self.assertIn("not found", rows["cover.ipt"]["reason"])
        self.assertEqual(reply["schema"], "dutchman.module-written/1")
        self.assertIs(reply["ok"], True)
        self.assertEqual(reply["history"], "none")

    def test_a_nested_assembly_is_counted_over_all_levels(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            wheels = top / "parts/part-2"
            put_assembly(
                top,
                [part(1, "Frame", "file frame"), part(2, "Wheel set", "file set", "assembly"),
                 part(3, "Bolt", "file bolt"), part(4, "Plate"), part(5, "Plate 2")],
                [instance(1, 1), instance(2, 2), instance(3, 2, visible=False),
                 instance(4, 3), instance(5, 3, state="unread"), instance(6, 4), instance(7, 5)],
                notes=[{"severity": "dropped", "about": "occurrence \"Lid\"", "message": "suppressed; left out"},
                       {"severity": "info", "message": "about something else"}],
                steps=[{"id": "s1", "operation": {"kind": "extrude"}},
                       {"id": "s2", "operation": {"kind": "from_the_future"}}])
            put_assembly(
                wheels,
                [part(1, "Wheel", "file wheel"), part(2, "Bolt", "file bolt"),
                 unread(3, "Script", "scripts are not supported yet")],
                [instance(1, 1), instance(2, 1), instance(3, 2), instance(4, 2),
                 instance(5, 2, visible=False), instance(6, 3)])
            put_part(top / "parts/part-1", [{"id": "a", "material": {"name": "Steel", "density": 7.85}},
                                            {"id": "b", "material": {"name": "Steel"}}])
            put_part(top / "parts/part-3", [{"id": "a", "material": {"density": 7.85}}])
            put_part(top / "parts/part-4", [{"id": "a", "material": {"name": "Oak"}}, {"id": "b"}])
            put_part(top / "parts/part-5")
            put_part(wheels / "parts/part-1")
            put_part(wheels / "parts/part-2", [{"id": "a", "material": {"density": 7.85}}])
            reply, rows = self.write(top)
        # The sub-assembly is no row: what it holds is.
        self.assertEqual(set(rows), {"Frame", "Wheel", "Bolt", "Script", "Plate", "Plate 2"})
        self.assertEqual(self.counts(rows["Frame"]), [1, 0, 0])
        # Two in each of two sets, and one set is hidden.
        self.assertEqual(self.counts(rows["Wheel"]), [4, 2, 0])
        # Three in each set, one of them hidden by itself, and two beside the sets.
        self.assertEqual(self.counts(rows["Bolt"]), [8, 4, 1])
        self.assertEqual(self.counts(rows["Script"]), [2, 1, 0])
        self.assertEqual(rows["Script"]["part"], "part-2/part-3")
        self.assertEqual(rows["Script"]["reason"], "scripts are not supported yet")
        self.assertEqual(rows["Frame"]["material"], "Steel")
        self.assertEqual(rows["Bolt"]["material"], "density 7.85 g/cm3")
        # One body without a material isn't covered by the other one's.
        self.assertEqual(rows["Plate"]["material"], "Oak; not_stated")
        self.assertEqual(rows["Plate 2"]["material"], "not_stated")

        self.assertEqual([step["id"] for step in reply["steps"]], ["s1", "s2"])
        self.assertEqual({step["outcome"] for step in reply["steps"]}, {"dropped"})
        messages = [entry["message"] for entry in reply["notes"]]
        self.assertTrue(any("Lid" in message for message in messages), messages)
        self.assertFalse(any("something else" in message for message in messages), messages)

    def test_a_part_in_a_sub_assembly_without_a_placement_is_not_placed_either(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            put_assembly(top, [part(1, "Set", kind="assembly")],
                         [instance(1, 1), instance(2, 1, state="unread")])
            put_assembly(top / "parts/part-1", [part(1, "Wheel")], [instance(1, 1), instance(2, 1)])
            put_part(top / "parts/part-1/parts/part-1")
            _, rows = self.write(top)
        self.assertEqual(self.counts(rows["Wheel"]), [4, 0, 2])

    def test_a_readable_copy_takes_the_place_of_an_unread_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            put_assembly(top, [unread(1, "Bolt", "over the limit", "file bolt"), part(2, "Bolt", "file bolt")],
                         [instance(1, 1), instance(2, 2)])
            put_part(top / "parts/part-2")
            _, rows = self.write(top)
        self.assertEqual(rows["Bolt"]["state"], "handed_over")
        self.assertEqual(rows["Bolt"]["reason"], "")
        self.assertEqual(self.counts(rows["Bolt"]), [2, 0, 0])

    def test_a_material_that_is_on_no_body_is_named_once(self):
        def left_out(message):
            return {"severity": "degraded", "about": "material", "message": message}

        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            put_assembly(top, [part(1, "Set", kind="assembly"), part(2, "Lid")], [instance(1, 1), instance(2, 2)],
                         notes=[left_out("the material Ash is left out")])
            put_assembly(top / "parts/part-1", [part(1, "Bolt")], [instance(1, 1)],
                         notes=[left_out("the material Elm is left out")])
            put_part(top / "parts/part-1/parts/part-1", [{"id": "a"}],
                     [left_out("the material Ash is left out"), left_out("the material Fir is left out")])
            put_part(top / "parts/part-2")
            reply, rows = self.write(top)
        self.assertEqual(rows["Bolt"]["material"], "not_stated")
        said = [entry["message"] for entry in reply["notes"] if "material column" in entry["message"]]
        self.assertEqual([message.split(": ")[1] for message in said],
                         ["the material Ash is left out", "the material Elm is left out",
                          "the material Fir is left out"])

    def test_many_notes_are_cut_and_counted(self):
        notes = [{"severity": "dropped", "about": "lid %d" % number, "message": "left out"} for number in range(23)]
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            put_assembly(top, [part(1, "Bolt")], [instance(1, 1)], notes=notes)
            put_part(top / "parts/part-1")
            reply, _ = self.write(top)
        dropped = [entry["message"] for entry in reply["notes"] if entry["severity"] == "Dropped"]
        self.assertEqual(len(dropped), 21)
        self.assertTrue(dropped[-1].startswith("3 more"), dropped[-1])

    def test_a_name_never_runs_as_a_formula(self):
        names = ["=1+1", "+1", "-5 plate", "@SUM(A1)", "  =1+1", "\t=1+1", "a\n=1+1", "\uff1d1+1", "plain, \"x\""]
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            put_assembly(top, [unread(number, name, "=2+2") for number, name in enumerate(names, start=1)],
                         [instance(number, number) for number in range(1, len(names) + 1)])
            _, rows = self.write(top)
        self.assertEqual(set(rows), {"'=1+1", "'+1", "'-5 plate", "'@SUM(A1)", "'  =1+1", "' =1+1", "a =1+1",
                                     "'\uff1d1+1", "plain, \"x\""})
        self.assertEqual({row["reason"] for row in rows.values()}, {"'=2+2"})

    def test_a_single_part_is_a_list_of_one(self):
        reply, rows = self.write(EXAMPLES / "freecad-pad-pocket-fillet")
        self.assertEqual(set(rows), {"design_history"})
        self.assertEqual(self.counts(rows["design_history"]), [1, 0, 0])
        history = json.loads((EXAMPLES / "freecad-pad-pocket-fillet/history.json").read_text(encoding="utf-8"))
        self.assertEqual([step["id"] for step in reply["steps"]], [step["id"] for step in history["steps"]])

    def refused(self, change):
        """What the module says about an assembly after `change`. It writes no file."""
        with tempfile.TemporaryDirectory() as tmp:
            top = Path(tmp) / "handover"
            put_assembly(top, [part(1, "Bolt")], [instance(1, 1)])
            put_part(top / "parts/part-1")
            change(top)
            out = Path(tmp) / "parts.csv"
            code, reply = self.run_module("write", str(top), "--out", str(out))
            self.assertNotEqual(code, 0)
            self.assertFalse(out.exists())
        self.assertIs(reply["ok"], False)
        return reply["message"]

    def test_a_newer_schema_is_refused_with_a_message(self):
        message = self.refused(lambda top: put(top / "assembly.json", {"schema": "dutchman.assembly/2"}))
        self.assertIn("dutchman.assembly/1", message)

    def test_a_part_folder_outside_the_assembly_is_not_read(self):
        for folder in ("../elsewhere", "/etc", "parts/../..", "parts\\part-1", "C:", "", 7):
            row = dict(part(1, "Bolt"), folder=folder)
            message = self.refused(lambda top: put_assembly(top, [row], [instance(1, 1)]))
            self.assertIn("not inside", message, folder)

    def test_a_folder_without_a_history_is_refused(self):
        self.assertIn("history.json", self.refused(lambda top: (top / "history.json").unlink()))


if __name__ == "__main__":
    unittest.main()
