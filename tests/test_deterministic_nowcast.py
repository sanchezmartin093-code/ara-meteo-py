"""Network-free tests for the deterministic nowcast prototype."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "build_deterministic_nowcast.py"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


class TestDeterministicNowcast(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/build_deterministic_nowcast.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_fresh_fixture_produces_fields(self) -> None:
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
                    "steering": {
                        "status": "ok",
                        "fresh": True,
                        "u_kmh": 10.0,
                        "v_kmh": 5.0,
                    }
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
            out = root / "nowcast.json"
            proc = run(
                [
                    "scripts/build_deterministic_nowcast.py",
                    "--inputs",
                    str(paths["inputs.json"]),
                    "--goes-numeric",
                    str(paths["numeric.json"]),
                    "--goes-motion",
                    str(paths["motion.json"]),
                    "--out",
                    str(out),
                    "--leads",
                    "15,30",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema"], "ara-alert/deterministic-nowcast/v1")
            self.assertIn(payload["status"], {"ok", "degraded"})
            self.assertEqual(payload["motion"]["source"], "blend")
            self.assertEqual(len(payload["leads"]), 2)
            self.assertEqual(len(payload["leads"][0]["bt_c13_c"]), 9)
            self.assertGreater(payload["leads"][0]["physics"]["coverage"], 0)
            self.assertIn("ablation", payload["quality"])

    def test_real_state_fails_closed(self) -> None:
        inputs = ROOT / "datos" / "outputs" / "nowcast_inputs.json"
        if not inputs.exists():
            self.skipTest("nowcast_inputs.json is not present")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nowcast.json"
            proc = run(
                [
                    "scripts/build_deterministic_nowcast.py",
                    "--inputs",
                    str(inputs),
                    "--out",
                    str(out),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertIn(
                payload["status"], {"insufficient_data", "degraded", "ok"}
            )
            if payload["status"] == "insufficient_data":
                self.assertEqual(payload["leads"], [])
                self.assertIn("reason", payload)


if __name__ == "__main__":
    unittest.main()
