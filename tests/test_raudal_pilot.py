"""Validation for the street-level Raudal pilot layers ported from Raudales_AMA_PY."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "datos" / "raudal"
WEB = ROOT / "web" / "public" / "data"


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


class RaudalPilotTest(unittest.TestCase):
    def test_manifest_counts_and_hashes(self) -> None:
        manifest = load(DATA / "pilot_manifest.json")
        self.assertEqual(manifest["product"], "raudal_pilot_layers")
        self.assertGreater(manifest["counts"]["segments"], 1000)
        self.assertEqual(manifest["counts"]["sen_points"], 11)
        self.assertGreater(manifest["counts"]["facilities"], 100)
        self.assertEqual(len(manifest["source_files"]["segments_sha256"]), 64)
        self.assertEqual(len(manifest["source_files"]["sen_points_sha256"]), 64)
        self.assertEqual(manifest["counts"]["event_crosswalk"], 4)

    def test_segment_geojson(self) -> None:
        payload = load(DATA / "mburicao_segments.geojson")
        self.assertEqual(payload["type"], "FeatureCollection")
        self.assertEqual(len(payload["features"]), 3147)
        first = payload["features"][0]
        self.assertEqual(first["geometry"]["type"], "LineString")
        self.assertEqual(len(first["geometry"]["coordinates"]), 2)
        for key in ("edge_id", "population", "cn", "hand_m", "twi"):
            self.assertIn(key, first["properties"])

    def test_sen_points(self) -> None:
        payload = load(DATA / "sen_critical_points.geojson")
        self.assertEqual(len(payload["features"]), 11)
        for feature in payload["features"]:
            self.assertEqual(feature["geometry"]["type"], "Point")
            self.assertIsNotNone(feature["properties"]["id"])
            self.assertIsNotNone(feature["properties"]["name"])

    def test_facilities_categories(self) -> None:
        payload = load(DATA / "critical_facilities.geojson")
        categories = {f["properties"]["category"] for f in payload["features"]}
        self.assertTrue(categories <= {"education", "health", "energy"})
        self.assertGreater(len(payload["features"]), 100)

    def test_web_copies_exist(self) -> None:
        for name in ("raudal_pilot_segments.geojson", "raudal_sen_points.geojson",
                     "raudal_facilities.geojson"):
            self.assertTrue((WEB / name).exists(), name)


if __name__ == "__main__":
    unittest.main()
