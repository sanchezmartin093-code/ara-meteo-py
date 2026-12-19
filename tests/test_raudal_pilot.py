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
                     "raudal_facilities.geojson",
                     "raudal_gran_asuncion_segments.geojson",
                     "raudal_susceptibility_gran_asuncion.json"):
            self.assertTrue((WEB / name).exists(), name)

    def test_local_250m_susceptibility_grid(self) -> None:
        payload = load(ROOT / "datos" / "static" / "raudal_susceptibility_gran_asuncion.json")
        self.assertEqual(payload["product"], "raudal_susceptibility_local")
        nx, ny = payload["nx"], payload["ny"]
        self.assertEqual((nx, ny), (180, 152))
        self.assertEqual(payload["approx_res_m"], 250)
        self.assertAlmostEqual(payload["res_deg"], 0.0025)
        weights = payload["weight"]
        self.assertEqual(len(weights), nx * ny)
        finite = [v for v in weights if v is not None]
        self.assertGreater(len(finite), 5000)
        self.assertTrue(all(0.0 <= v <= 1.0 for v in finite))
        self.assertLessEqual(max(finite), 1.0)
        self.assertGreater(payload["window_stats"]["mean"], 0.4)
        # Web copy must be byte-identical to the tracked grid.
        self.assertEqual(
            (WEB / "raudal_susceptibility_gran_asuncion.json").read_text(encoding="utf-8"),
            (ROOT / "datos" / "static" / "raudal_susceptibility_gran_asuncion.json").read_text(encoding="utf-8"),
        )

    def test_local_hydro_and_corridor_attributes(self) -> None:
        hydro = load(ROOT / "datos" / "static" / "raudal_hydro_gran_asuncion.json")
        self.assertEqual(hydro["product"], "raudal_hydro_local")
        nx, ny = hydro["nx"], hydro["ny"]
        self.assertEqual((nx, ny), (180, 152))
        for field in ("flow_accum_ha", "hand_m", "twi"):
            self.assertEqual(len(hydro[field]), nx * ny)
            values = [float(v) for v in hydro[field] if v is not None]
            self.assertGreater(len(values), nx * ny * 0.95)
            self.assertTrue(all(v >= 0 for v in values))
        hand = [float(v) for v in hydro["hand_m"] if v is not None]
        self.assertLess(max(hand), 60.0)
        self.assertGreater(max(float(v) for v in hydro["flow_accum_ha"] if v is not None), 1000.0)
        corridors = load(DATA / "gran_asuncion_segments.geojson")
        manifest = load(DATA / "gran_asuncion_manifest.json")
        self.assertGreater(manifest["counts"]["with_hydro"], 4000)
        sample = [f["properties"] for f in corridors["features"] if f["properties"].get("hand_m") is not None]
        self.assertGreater(len(sample), 4000)
        for props in sample[:50]:
            self.assertGreaterEqual(props["hand_m"], 0)
            self.assertGreaterEqual(props["twi"], 0)
            self.assertGreaterEqual(props["upstream_area_ha"], 0)
            self.assertLessEqual(props["area_aportante_ha"], 10.0)
            self.assertEqual(props["hydro_source"], "whitebox_srtm30_d8_100cell")

    def test_gran_asuncion_corridors(self) -> None:
        payload = load(DATA / "gran_asuncion_segments.geojson")
        manifest = load(DATA / "gran_asuncion_manifest.json")
        self.assertEqual(manifest["product"], "raudal_gran_asuncion_corridors")
        self.assertGreater(len(payload["features"]), 3000)
        self.assertEqual(manifest["counts"]["segments"], len(payload["features"]))
        municipalities = set(manifest["counts"]["municipalities"])
        for expected in ("Asunción", "Luque", "San Lorenzo", "Lambaré", "Ñemby",
                         "Villa Elisa", "Fernando de la Mora", "Capiatá",
                         "Mariano Roque Alonso", "Itauguá"):
            self.assertIn(expected, municipalities)
        for feature in payload["features"][:50]:
            props = feature["properties"]
            self.assertEqual(feature["geometry"]["type"], "LineString")
            self.assertEqual(props["data_quality"], "corridor_class_proxy")
            self.assertGreater(props["length_m"], 0)
            self.assertGreater(props["area_aportante_ha"], 0)
            self.assertTrue(props["diagnostic"])
        self.assertEqual(len(manifest["source_sha256"]), 64)


if __name__ == "__main__":
    unittest.main()
