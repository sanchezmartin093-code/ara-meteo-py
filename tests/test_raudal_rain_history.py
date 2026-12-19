"""Validation for public DMH daily precipitation context (exploratory)."""

from __future__ import annotations

import csv
import json
import math
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CSV_PATH = ROOT / "datos" / "raudal" / "event_daily_rain.csv"
STATIONS_PATH = ROOT / "datos" / "raudal" / "dmh_stations.csv"
REPORT_PATH = ROOT / "datos" / "outputs" / "raudal_event_rain_report.json"
WEB_REPORT = ROOT / "web" / "public" / "data" / "raudal_event_rain_report.json"
EVENTS_PATH = ROOT / "datos" / "raudal" / "real_events.csv"


class TestRaudalRainHistory(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        with CSV_PATH.open("r", encoding="utf-8", newline="") as handle:
            cls.rows = list(csv.DictReader(handle))
        with EVENTS_PATH.open("r", encoding="utf-8", newline="") as handle:
            cls.events = list(csv.DictReader(handle))
        cls.report = json.loads(REPORT_PATH.read_text(encoding="utf-8"))

    def test_schema_and_coverage(self) -> None:
        required = {
            "event_id", "event_date", "locality", "impact_level", "station_code",
            "station_name", "distance_km", "daily_rain_mm", "status",
        }
        self.assertTrue(required.issubset(set(self.rows[0].keys())))
        self.assertEqual(len(self.rows), 31)
        self.assertEqual(len({r["event_id"] for r in self.rows}), 31)
        self.assertEqual(
            {r["event_id"] for r in self.rows},
            {e["event_id"] for e in self.events},
        )

    def test_values_are_plausible_public_context(self) -> None:
        matched = [r for r in self.rows if r["status"] == "public_dmh_daily_station"]
        self.assertEqual(len(matched), 31)
        for row in matched:
            rain = float(row["daily_rain_mm"])
            distance = float(row["distance_km"])
            self.assertTrue(math.isfinite(rain) and 0 <= rain <= 500)
            self.assertTrue(math.isfinite(distance) and 0 <= distance <= 120)
            self.assertTrue(row["station_code"])
            self.assertTrue(row["station_name"])
        self.assertGreaterEqual(
            sum(1 for r in matched if float(r["daily_rain_mm"]) >= 20), 15
        )

    def test_report_is_explicitly_exploratory(self) -> None:
        self.assertEqual(self.report["status"], "exploratory_public_daily_rain_context")
        self.assertFalse(self.report["calibration_ready"])
        self.assertEqual(self.report["n_events"], 31)
        self.assertEqual(self.report["n_events_with_station"], 31)
        self.assertEqual(self.report["n_dates_ok"], 29)
        self.assertIn("not 10-minute", self.report["caveat"])
        self.assertIn("not verified raudal impact", self.report["caveat"])
        self.assertEqual(
            json.loads(WEB_REPORT.read_text(encoding="utf-8"))["status"],
            "exploratory_public_daily_rain_context",
        )

    def test_station_metadata_table(self) -> None:
        with STATIONS_PATH.open("r", encoding="utf-8", newline="") as handle:
            stations = list(csv.DictReader(handle))
        self.assertGreaterEqual(len(stations), 80)
        codes = {s["code"] for s in stations}
        self.assertEqual(len(codes), len(stations))
        for station in stations[:20]:
            self.assertTrue(-90 <= float(station["lat"]) <= 90)
            self.assertTrue(-180 <= float(station["lon"]) <= 180)


if __name__ == "__main__":
    unittest.main()
