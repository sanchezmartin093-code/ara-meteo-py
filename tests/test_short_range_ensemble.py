"""Network-free tests for the short-range motion-perturbation ensemble."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "build_short_range_ensemble.py"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


class TestShortRangeEnsemble(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/build_short_range_ensemble.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_fresh_fixture_produces_members(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            inputs = {
                "schema": "ara-alert/nowcast-inputs/v1",
                "reference_utc": "2026-12-13T10:30:00Z",
                "status": "ok",
                "sensor_mask": {
                    "goes_c13": True,
                    "goes_glm": True,
                    "surface_dmh": True,
                    "surface_ombg": True,
                    "nwp_gfs": True,
                    "nwp_gefs": True,
                    "nwp_wrf": True,
                    "nwp_ecmwf": True,
                    "optical_flow": False,
                },
                "derived": {
                    "steering": {"status": "ok", "fresh": True, "u_kmh": 10.0, "v_kmh": 5.0}
                },
            }
            numeric = {
                "nx": 3,
                "ny": 3,
                "bbox": [-60.0, -30.0, -50.0, -20.0],
                "bt_c13_c": [-40, -35, -20, -45, -30, -10, -50, -25, 0],
                "glm_flash_density": [1, 0.5, 0, 2, 0, 0, 3, 0, 0],
            }
            motion = {
                "status": "research-not-integrated",
                "score": 0.9,
                "peak_margin": 0.1,
                "confidence": "high",
                "motion": {"u_kmh": 10.0, "v_kmh": 5.0},
            }
            paths = {}
            for name, value in [
                ("inputs.json", inputs),
                ("numeric.json", numeric),
                ("motion.json", motion),
            ]:
                path = root / name
                path.write_text(json.dumps(value), encoding="utf-8")
                paths[name] = path
            out = root / "ensemble.json"
            proc = run(
                [
                    "scripts/build_short_range_ensemble.py",
                    "--inputs",
                    str(paths["inputs.json"]),
                    "--goes-numeric",
                    str(paths["numeric.json"]),
                    "--goes-motion",
                    str(paths["motion.json"]),
                    "--out",
                    str(out),
                    "--members",
                    "4",
                    "--seed",
                    "7",
                    "--leads",
                    "15",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema"], "ara-alert/short-range-ensemble/v1")
            self.assertEqual(len(payload["members"]), 4)
            self.assertEqual(len(payload["leads"]), 1)
            lead = payload["leads"][0]
            self.assertEqual(len(lead["bt_p50_c"]), 9)
            self.assertTrue(
                all(v is None or 0 <= v <= 1 for v in lead["p_cold_cloud"])
            )
            self.assertTrue(payload["uncalibrated"])
            self.assertTrue(payload["quality"]["uncalibrated"])
            self.assertEqual(payload["quality"]["spread_inflation"], 3.0)

    def test_real_state_fails_closed_or_runs(self) -> None:
        inputs = ROOT / "datos" / "outputs" / "nowcast_inputs.json"
        if not inputs.exists():
            self.skipTest("nowcast_inputs.json is not present")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "ensemble.json"
            proc = run(
                [
                    "scripts/build_short_range_ensemble.py",
                    "--inputs",
                    str(inputs),
                    "--out",
                    str(out),
                    "--members",
                    "4",
                    "--leads",
                    "15",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertIn(
                payload["status"], {"ok", "degraded", "insufficient_data"}
            )
            if payload["status"] == "insufficient_data":
                self.assertEqual(payload["leads"], [])


if __name__ == "__main__":
    unittest.main()
