"""Reproducibility tests for the 2026-12-08 case archive."""
from __future__ import annotations

import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CASE = ROOT / "auditoria" / "fase0_linea_base" / "2026-12-08"


class TestCaseArchive(unittest.TestCase):
    def test_metrics_exist(self) -> None:
        m = json.loads((CASE / "derivados" / "metricas_clave.json").read_text())
        self.assertEqual(m["peak_gust_kt"], 40)
        self.assertAlmostEqual(m["peak_gust_kmh"], 74.1, places=1)
        self.assertEqual(m["peak_gust_dir_deg"], 70)
        self.assertEqual(m["min_qnh_hpa"], 998)
        self.assertEqual(m["peak_gust_time_local"], "2026-12-08 21:56")

    def test_pressure_tendency(self) -> None:
        m = json.loads((CASE / "derivados" / "metricas_clave.json").read_text())
        self.assertLess(m["max_pressure_fall_hpa_per_h"], -10)
        self.assertGreaterEqual(m["pressure_amplitude_hpa"], 12)

    def test_outage_and_speci(self) -> None:
        m = json.loads((CASE / "derivados" / "metricas_clave.json").read_text())
        self.assertEqual(m["nil_first_local"], "2026-12-08 22:00")
        self.assertGreaterEqual(m["nil_hours"], 6)
        self.assertGreaterEqual(m["n_speci"], 5)

    def test_goes_products(self) -> None:
        p = CASE / "derivados" / "goes19_bt_asuncion.csv"
        self.assertTrue(p.exists())
        lines = p.read_text().strip().splitlines()
        self.assertEqual(len(lines), 5)  # header + 4 frames

    def test_manifest_present(self) -> None:
        m = json.loads((CASE / "MANIFEST.json").read_text())
        self.assertEqual(m["case"], "2026-12-08_temporal_ASU")
        self.assertIn("not_frozen", m)
        self.assertGreaterEqual(len(m["files"]), 8)

    def test_no_blitzortung_as_source(self) -> None:
        cfg = (ROOT / "config.yml").read_text().lower()
        self.assertIn("blitzortung", cfg)
        self.assertIn("excluded", cfg)


if __name__ == "__main__":
    unittest.main()
