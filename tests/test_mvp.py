"""Contract tests for the continuous South America / Paraguay MVP prototype."""
from __future__ import annotations

import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MVP_JSON = ROOT / "web" / "public" / "data" / "mvp_hourly.json"


class TestMvpPrototype(unittest.TestCase):
    def test_mvp_grid_contract(self) -> None:
        self.assertTrue(MVP_JSON.exists(), "web/data/mvp_hourly.json must exist")
        data = json.loads(MVP_JSON.read_text())
        self.assertTrue(data["meta"]["shadow_mode"])
        self.assertIn("DMH-DINAC", data["meta"]["disclaimer"])
        self.assertEqual(data["meta"]["forecast_hours"], [0, 1, 2, 3, 6, 12, 18, 24])

        grid = data["meta"]["grid"]
        expected_len = grid["nx"] * grid["ny"]
        frame0 = data["frames"]["0"]
        for key in ("rain", "storm", "wind_gust", "hail_proxy", "flash_flood"):
            arr = frame0[key]
            self.assertEqual(len(arr), expected_len)
            self.assertGreaterEqual(min(arr), 0)
            self.assertLessEqual(max(arr), 100)
        self.assertIsInstance(frame0["polygons"], list)

    def test_web_entry_files_exist(self) -> None:
        for fname in ("index.html", "package.json", "vite.config.js", "src/App.svelte", "src/main.js"):
            self.assertTrue((ROOT / "web" / fname).exists(), f"Missing web/{fname}")


if __name__ == "__main__":
    unittest.main()
