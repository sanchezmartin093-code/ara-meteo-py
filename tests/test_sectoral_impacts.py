"""Network-free tests for the conservative sectoral impact matrix."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "build_sectoral_impacts.py"
HINDCAST = ROOT / "datos" / "hindcast" / "snapshots"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


class TestSectoralImpacts(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/build_sectoral_impacts.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_live_fixture_and_demo_gate(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            values = {
                "rain": [10, 20, 30, 40, 50, 60, 70, 80, 90],
                "storm": [0, 10, 20, 30, 40, 50, 60, 70, 80],
                "wind_gust": [0, 0, 0, 0, 80, 0, 0, 0, 0],
                "hail_proxy": [0, 0, 0, 0, 0, 0, 0, 0, 0],
                "flash_flood": [0, 0, 0, 0, 0, 0, 0, 0, 90],
            }
            snapshot = {
                "meta": {"data_mode": "live_gfs_gefs", "generated_utc": "2026-12-13T10:30:00Z"},
                "py_grid": {"bbox": [-60, -30, -50, -20], "nx": 3, "ny": 3},
                "py_frames": {"0": values, "1": values},
            }
            live_path = root / "live.json"
            live_path.write_text(json.dumps(snapshot), encoding="utf-8")
            layers = {
                "bbox": [-60, -30, -50, -20],
                "nx": 3,
                "ny": 3,
                "layers": {
                    "power_grid": [1.0] * 9,
                    "road_mobility": [1.0] * 9,
                    "outdoor_safety": [1.0] * 9,
                },
            }
            layers_path = root / "sector_layers.json"
            layers_path.write_text(json.dumps(layers), encoding="utf-8")
            raudal = {"bbox": [-60, -30, -50, -20], "nx": 3, "ny": 3, "weight": [1.0] * 9}
            raudal_path = root / "raudal.json"
            raudal_path.write_text(json.dumps(raudal), encoding="utf-8")
            out = root / "out.json"
            proc = run(
                [
                    "scripts/build_sectoral_impacts.py",
                    "--snapshot",
                    str(live_path),
                    "--lat",
                    "-30",
                    "--lon",
                    "-50",
                    "--sector-layers",
                    str(layers_path),
                    "--raudal",
                    str(raudal_path),
                    "--out",
                    str(out),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema"], "ara-alert/sectoral-impacts/v1")
            self.assertEqual(payload["status"], "degraded")
            self.assertFalse(payload["is_calibrated"])
            self.assertIsNotNone(payload["vulnerability_layer"])
            self.assertTrue(any("power_grid" in item for item in payload["vulnerability_layer"]))
            self.assertEqual(len(payload["leads"]), 2)
            sectors = payload["leads"][0]["sectors"]
            self.assertEqual(sectors["urban_flash_flood_raudales"]["level"], "rojo")
            self.assertEqual(sectors["power_grid"]["index"], 80)
            self.assertEqual(sectors["power_grid"]["vulnerability"], 1.0)
            self.assertIsNotNone(sectors["power_grid"]["vulnerability_layer"])

            demo = dict(snapshot)
            demo["meta"] = {"data_mode": "demo_fallback", "generated_utc": "2026-12-13T10:30:00Z"}
            demo_path = root / "demo.json"
            demo_path.write_text(json.dumps(demo), encoding="utf-8")
            demo_out = root / "demo_out.json"
            proc = run(
                [
                    "scripts/build_sectoral_impacts.py",
                    "--snapshot",
                    str(demo_path),
                    "--out",
                    str(demo_out),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(demo_out.read_text(encoding="utf-8"))
            self.assertEqual(payload["status"], "insufficient_data")
            self.assertEqual(payload["leads"], [])

    def test_hindcast_snapshot_is_descriptive(self) -> None:
        if not HINDCAST.exists():
            self.skipTest("hindcast snapshots are not present")
        snapshots = sorted(HINDCAST.glob("mvp_*.json"))
        if not snapshots:
            self.skipTest("hindcast snapshots are not present")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "sectoral.json"
            proc = run(
                [
                    "scripts/build_sectoral_impacts.py",
                    "--snapshot",
                    str(snapshots[-1]),
                    "--out",
                    str(out),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["status"], "degraded")
            self.assertEqual(payload["source"]["mode"], "hindcast")
            self.assertGreaterEqual(len(payload["leads"]), 1)


if __name__ == "__main__":
    unittest.main()
