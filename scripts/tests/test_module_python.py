"""examples/module-python: the Python module answers `info` and `write` the way Dutchman reads them."""
from pathlib import Path
import csv
import json
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
MODULE = ROOT / "examples/module-python/dutchman-steps-csv"
EXAMPLE = ROOT / "docs/examples/module-history/freecad-pad-pocket-fillet"


@unittest.skipUnless(sys.version_info >= (3, 6), "skipped: the example module needs Python 3.6 or newer")
class ModulePython(unittest.TestCase):
    def run_module(self, *args):
        done = subprocess.run([sys.executable, "-I", str(MODULE), *args], capture_output=True, text=True)
        return done.returncode, json.loads(done.stdout)

    def read_rows(self, path):
        with open(path, newline="", encoding="utf-8") as handle:
            return list(csv.DictReader(handle))

    def folder(self, tmp, history, manifest=None):
        folder = Path(tmp) / "handover"
        folder.mkdir()
        manifest = manifest or {"schema": "dutchman.handover/1", "history": "history.json", "shape": None,
                                "shape_missing": "The design has no body."}
        (folder / "manifest.json").write_text(json.dumps(manifest))
        (folder / "history.json").write_text(json.dumps(history))
        return folder

    def test_info_names_the_module_as_dutchman_requires(self):
        code, info = self.run_module("info", "--json")
        self.assertEqual(code, 0)
        self.assertEqual(info["schema"], "dutchman.module-info/1")
        self.assertEqual(info["name"], MODULE.name[len("dutchman-"):])
        self.assertEqual(info["interface"], 1)
        self.assertEqual(info["writes"], ["csv"])

    def test_writes_a_row_and_an_outcome_for_every_step(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "part.csv"
            code, reply = self.run_module("write", str(EXAMPLE), "--out", str(out), "--json")
            self.assertEqual(code, 0)
            rows = self.read_rows(out)
        history = json.loads((EXAMPLE / "history.json").read_text())
        self.assertEqual([row["id"] for row in rows], [step["id"] for step in history["steps"]])
        self.assertEqual([step["id"] for step in reply["steps"]], [step["id"] for step in history["steps"]])
        self.assertEqual(reply["history"], "kept")
        pad = next(row for row in rows if row["name"] == "Pad")
        self.assertIn("first.distance=10.0 mm", pad["sizes"])

    def test_unread_and_unknown_kinds_are_dropped_with_a_reason(self):
        history = {"schema": "dutchman.history/1", "state": "partial", "steps": [
            {"id": "a", "name": "Loft", "operation": {"kind": "unread", "reason": "Lofts are not read yet."}},
            {"id": "b", "name": "Twist", "operation": {"kind": "twist_from_the_future"}},
            {"id": "c", "name": "Block", "suppressed": None, "operation": {"kind": "box"}},
        ]}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "part.csv"
            code, reply = self.run_module("write", str(self.folder(tmp, history)), "--out", str(out))
            self.assertEqual(code, 0)
            rows = self.read_rows(out)
        outcomes = {step["id"]: step for step in reply["steps"]}
        self.assertEqual(outcomes["a"], {"id": "a", "outcome": "dropped", "reason": "Lofts are not read yet."})
        self.assertEqual(outcomes["b"]["outcome"], "dropped")
        self.assertIn("twist_from_the_future", outcomes["b"]["reason"])
        self.assertEqual(outcomes["c"]["outcome"], "mapped")
        self.assertEqual(reply["history"], "partly")
        self.assertEqual(rows[2]["suppressed"], "not_stated")

    def test_every_kind_the_history_document_describes_is_listed(self):
        kinds = ["pattern", "mirror", "sheet_base", "sheet_edge_flange", "sheet_attached_plate",
                 "sheet_bend", "combine", "split_body", "move_bodies", "delete_bodies"]
        history = {"schema": "dutchman.history/1", "state": "complete", "steps": [
            {"id": "s%d" % number, "name": kind, "operation": {"kind": kind}}
            for number, kind in enumerate(kinds)
        ]}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "part.csv"
            code, reply = self.run_module("write", str(self.folder(tmp, history)), "--out", str(out))
            self.assertEqual(code, 0)
        self.assertEqual({step["outcome"] for step in reply["steps"]}, {"mapped"})
        self.assertEqual(reply["history"], "kept")

    def test_a_sweep_is_dropped_with_a_reason_whatever_its_path(self):
        paths = [
            {"kind": "curves", "sketch": "s", "curves": ["a", "b"], "path_direction": "not_stated",
             "order": "from_ends", "path_start": "not_stated"},
            {"kind": "curves_3d", "sketch": "p", "curves": ["a"], "path_direction": "not_stated"},
            {"kind": "curves_of_sketches", "curves": [{"sketch": "s", "curve": "a"}],
             "path_direction": "not_stated"},
            {"kind": "shapes", "shapes": [{"kind": "line", "start": [0, 0, 0], "end": [1, 0, 0]}],
             "path_direction": "not_stated"},
        ]
        history = {"schema": "dutchman.history/1", "state": "read", "steps": [
            {"id": "s%d" % number, "name": "Pipe", "operation": {"kind": "sweep", "path": path}}
            for number, path in enumerate(paths)
        ]}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "part.csv"
            code, reply = self.run_module("write", str(self.folder(tmp, history)), "--out", str(out))
            self.assertEqual(code, 0)
            rows = self.read_rows(out)
        self.assertEqual({step["outcome"] for step in reply["steps"]}, {"dropped"})
        self.assertTrue(all("sweep" in step["reason"] for step in reply["steps"]))
        self.assertEqual({row["sizes"] for row in rows}, {""})

    def test_a_newer_schema_is_refused_with_a_message(self):
        history = {"schema": "dutchman.history/2", "steps": []}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "part.csv"
            code, reply = self.run_module("write", str(self.folder(tmp, history)), "--out", str(out))
            self.assertNotEqual(code, 0)
            self.assertFalse(out.exists())
        self.assertFalse(reply["ok"])
        self.assertIn("dutchman.history/1", reply["message"])

    def test_a_manifest_path_is_not_followed(self):
        manifest = {"schema": "dutchman.handover/1", "history": "../history.json"}
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "part.csv"
            code, reply = self.run_module("write", str(self.folder(tmp, {}, manifest)), "--out", str(out))
            self.assertNotEqual(code, 0)
        self.assertFalse(reply["ok"])


if __name__ == "__main__":
    unittest.main()
