import csv
import unittest
from datetime import date
from pathlib import Path

CATALOG = Path(__file__).resolve().parents[1] / "datos" / "raudal" / "real_events.csv"
REQUIRED = [
    "event_id",
    "event_date",
    "regime",
    "event_time_utc",
    "dept_id",
    "locality",
    "impact_level",
    "impact_type",
    "source",
    "source_url",
    "confidence",
    "notes",
]
LEVELS = {"low", "moderate", "high", "extreme"}
CONFIDENCE = {"low", "medium", "high"}
REGIMES = {"convective", "frontal", "isolated", "unknown"}


class TestRaudalCatalog(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with CATALOG.open(newline="", encoding="utf-8") as fh:
            cls.rows = list(csv.DictReader(fh))
        cls.header = list(cls.rows[0].keys()) if cls.rows else []

    def test_schema(self):
        self.assertEqual(self.header, REQUIRED)

    def test_at_least_thirty_events(self):
        self.assertGreaterEqual(len(self.rows), 30)

    def test_unique_ids_and_iso_dates(self):
        ids = [r["event_id"] for r in self.rows]
        self.assertEqual(len(ids), len(set(ids)))
        for row in self.rows:
            date.fromisoformat(row["event_date"])

    def test_domains_and_urls(self):
        for row in self.rows:
            self.assertIn(row["impact_level"], LEVELS)
            self.assertIn(row["confidence"], CONFIDENCE)
            self.assertIn(row["regime"], REGIMES)
            self.assertEqual(row["impact_type"], "raudal")
            self.assertTrue(row["source_url"].startswith("https://"))
            self.assertTrue(row["dept_id"].strip())

    def test_has_life_threatening_case(self):
        self.assertTrue(any(r["impact_level"] == "extreme" for r in self.rows))


if __name__ == "__main__":
    unittest.main()
