"""Validation for the raudal event/segment calibration table."""

from __future__ import annotations

import csv
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CSV = ROOT / "datos" / "raudal" / "calibration_events.csv"
JSON = ROOT / "datos" / "outputs" / "raudal_calibration.json"


class RaudalCalibrationTest(unittest.TestCase):
    def test_summary_is_explicitly_insufficient(self) -> None:
        summary = json.loads(JSON.read_text(encoding="utf-8"))
        self.assertFalse(summary["calibration_ready"])
        self.assertEqual(summary["status"], "insufficient_event_truth")
        self.assertEqual(summary["n_matched_events"], 4)
        self.assertGreaterEqual(summary["n_positive_segments"], 1)

    def test_rows_have_required_labels(self) -> None:
        with CSV.open("r", encoding="utf-8", newline="") as handle:
            rows = list(csv.DictReader(handle))
        self.assertGreater(len(rows), 0)
        for row in rows:
            self.assertIn(row["observed"], {"0", "1"})
            self.assertTrue(row["edge_id"])
            self.assertTrue(row["label_quality"])
            self.assertTrue(row["source_type"])
        self.assertTrue((ROOT / "web" / "public" / "data" / "raudal_calibration.json").exists())
        self.assertTrue((ROOT / "web" / "public" / "data" / "raudal_calibration_events.csv").exists())


if __name__ == "__main__":
    unittest.main()
