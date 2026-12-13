"""Network-free tests for the multisensor nowcast input state."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "build_nowcast_inputs.py"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


class TestNowcastInputs(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/build_nowcast_inputs.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_builds_real_artifact(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nowcast_inputs.json"
            proc = run(
                [
                    "scripts/build_nowcast_inputs.py",
                    "--now-utc",
                    "2026-12-13T10:30:00Z",
                    "--out",
                    str(out),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema"], "ara-alert/nowcast-inputs/v1")
            self.assertEqual(payload["target"]["name"], "Asunción")
            self.assertIn(
                payload["status"], {"ok", "degraded", "insufficient_data"}
            )
            self.assertEqual(
                set(payload["sensor_mask"]),
                {
                    "goes_c13",
                    "goes_glm",
                    "surface_dmh",
                    "surface_ombg",
                    "nwp_gfs",
                    "nwp_gefs",
                    "nwp_wrf",
                    "nwp_ecmwf",
                    "optical_flow",
                },
            )
            self.assertTrue(
                all(isinstance(value, bool) for value in payload["sensor_mask"].values())
            )
            self.assertIn("data_quality", payload)
            self.assertEqual(payload["data_quality"]["status"], payload["status"])
            self.assertIn("cooling_rate", payload["derived"])
            self.assertIn("glm", payload["derived"])
            self.assertIn("pressure_tendency", payload["derived"])
            self.assertIn("steering", payload["derived"])
            self.assertEqual(
                len(payload["quality_flags"]), len(set(payload["quality_flags"]))
            )
            self.assertIn("This artifact is not an alert", payload["limitations"][0])

    def test_missing_sensor_never_becomes_calm(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nowcast_inputs.json"
            proc = run(
                [
                    "scripts/build_nowcast_inputs.py",
                    "--now-utc",
                    "2026-12-13T10:30:00Z",
                    "--goes-products",
                    str(Path(tmp) / "missing.json"),
                    "--gfs",
                    str(Path(tmp) / "missing_gfs.json"),
                    "--out",
                    str(out),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["status"], "insufficient_data")
            self.assertFalse(payload["sensor_mask"]["goes_c13"])
            self.assertFalse(payload["sensor_mask"]["nwp_gfs"])
            self.assertIn("goes_c13_missing", payload["quality_flags"])
            self.assertIn("nwp_gfs_missing", payload["quality_flags"])


if __name__ == "__main__":
    unittest.main()
