"""Synthetic body-centre comparisons; no CAD geometry."""
import copy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from stored_frame_positions import compare


class StoredFramePositions(unittest.TestCase):
    def setUp(self):
        self.report = {"completeness": {"unplaced": {"part": 1}}}
        self.measured = {"unit": "mm", "occurrences": {
            "part:1": {"part": "part", "bodies": {"body": [0, 0, 0]}}}}
        self.reference = copy.deepcopy(self.measured)
        self.reference.update(independent=True, source="synthetic independent reference")

    def status(self):
        return compare(self.report, self.measured, self.reference)[0]["status"]

    def test_boundary_and_euclidean_distance(self):
        self.reference["occurrences"]["part:1"]["bodies"]["body"] = [0.1, 0, 0]
        self.assertEqual(self.status(), "proven")
        self.reference["occurrences"]["part:1"]["bodies"]["body"] = [0.08, 0.08, 0]
        self.assertEqual(self.status(), "unproven")

    def test_converter_golden_is_not_proof(self):
        del self.reference["independent"]
        self.assertEqual(self.status(), "unproven")

    def test_missing_body_and_extra_body(self):
        for bodies in ({}, {"body": [0, 0, 0], "other": [0, 0, 0]}):
            self.reference["occurrences"]["part:1"]["bodies"] = bodies
            self.assertEqual(self.status(), "unproven")

    def test_missing_occurrence_count(self):
        self.report["completeness"]["unplaced"]["part"] = 2
        self.assertEqual(compare(self.report, self.measured, self.reference)[-1]["status"],
                         "unproven")

    def test_nonfinite_wrong_units_and_coordinates(self):
        for value in ([float("nan"), 0, 0], [0, 0], [True, 0, 0]):
            self.measured["occurrences"]["part:1"]["bodies"]["body"] = value
            with self.assertRaises(ValueError):
                self.status()
        self.measured["unit"] = "cm"
        with self.assertRaises(ValueError):
            self.status()
