"""Network-free tests for the live station verification connector."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "verify_live_stations.py"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


def fixture_snapshot(path: Path, data_mode: str = "live_gfs_gefs") -> None:
    values = {
        "rain": [0, 0, 0, 0, 0, 0, 0, 0, 0],
        "storm": [0, 0, 0, 0, 0, 0, 0, 0, 0],
        "wind_gust": [0, 0, 0, 0, 80, 0, 0, 0, 0],
        "hail_proxy": [0] * 9,
        "flash_flood": [0] * 9,
    }
    # Grid centred on SGAS so the station maps to the middle cell.
    payload = {
        "meta": {
            "data_mode": data_mode,
            "generated_utc": "2026-01-01T00:00:00Z",
            "forecast_hours": [0],
            "py_grid": {"bbox": [-58.5192, -26.2397, -56.5192, -24.2397], "nx": 3, "ny": 3},
        },
        "py_frames": {"0": values},
    }
    path.write_text(json.dumps(payload), encoding="utf-8")


class TestLiveStationVerification(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/verify_live_stations.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_matching_row_and_threshold(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "mvp_fixture.json"
            fixture_snapshot(snapshot)
            observations = root / "obs.csv"
            observations.write_text(
                "station_id,valid_utc,gust_kt,p01i\n"
                "SGAS,2026-01-01T00:10:00Z,50,0.0\n",
                encoding="utf-8",
            )
            out_csv = root / "out.csv"
            out_json = root / "out.json"
            proc = run(
                [
                    "scripts/verify_live_stations.py",
                    "--snapshot",
                    str(snapshot),
                    "--observations",
                    str(observations),
                    "--out-csv",
                    str(out_csv),
                    "--out-json",
                    str(out_json),
                    "--stations",
                    "SGAS",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            summary = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertEqual(summary["status"], "descriptive")
            self.assertEqual(summary["n_rows"], 1)
            self.assertEqual(summary["n_positive"], 1)
            self.assertFalse(summary["skill_claim"])
            lines = out_csv.read_text(encoding="utf-8").strip().splitlines()
            self.assertEqual(len(lines), 2)
            row = dict(zip(lines[0].split(","), lines[1].split(",")))
            self.assertEqual(row["forecast_wind_gust_index"], "80")
            self.assertEqual(row["gust_status"], "reported")
            self.assertEqual(row["observed_event"], "1")


    def test_fetch_asos_falls_back_to_stale_cache(self) -> None:
        from unittest import mock
        import importlib.util

        spec = importlib.util.spec_from_file_location("verify_live", SCRIPT)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            start = mod.parse_utc("2026-01-01T00:00:00Z")
            end = mod.parse_utc("2026-01-01T02:00:00Z")
            csv_path, meta_path = mod.cache_paths(["SGAS"], start, end, cache)
            csv_path.write_text("station,valid,sknt,gust,p01i\nSGAS,2026-01-01 00:00,10,20,0\n", encoding="utf-8")
            meta_path.write_text(
                json.dumps({"source": "Iowa Environmental Mesonet ASOS", "fetched_utc": "2026-01-01T00:00:00Z"}),
                encoding="utf-8",
            )
            with mock.patch.object(mod.urllib.request, "urlopen", side_effect=OSError("network down")):
                text, provenance = mod.fetch_asos(["SGAS"], start, end, cache, offline=False)
            self.assertIn("SGAS", text)
            self.assertIn("stale fallback", provenance)

    def test_demo_snapshot_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "mvp_demo.json"
            fixture_snapshot(snapshot, data_mode="demo_fallback")
            observations = root / "obs.csv"
            observations.write_text(
                "station_id,valid_utc,gust_kt,p01i\n"
                "SGAS,2026-01-01T00:00:00Z,40,0.0\n",
                encoding="utf-8",
            )
            proc = run(
                [
                    "scripts/verify_live_stations.py",
                    "--snapshot",
                    str(snapshot),
                    "--observations",
                    str(observations),
                    "--out-csv",
                    str(root / "out.csv"),
                    "--out-json",
                    str(root / "out.json"),
                    "--stations",
                    "SGAS",
                ]
            )
            self.assertEqual(proc.returncode, 1, proc.stderr)
            summary = json.loads((root / "out.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["status"], "insufficient_data")
            self.assertEqual(summary["n_rows"], 0)

    def test_missing_truth_is_explicit(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "mvp_fixture.json"
            fixture_snapshot(snapshot)
            observations = root / "obs.csv"
            observations.write_text("station_id,valid_utc,gust_kt,p01i\n", encoding="utf-8")
            proc = run(
                [
                    "scripts/verify_live_stations.py",
                    "--snapshot",
                    str(snapshot),
                    "--observations",
                    str(observations),
                    "--out-csv",
                    str(root / "out.csv"),
                    "--out-json",
                    str(root / "out.json"),
                    "--stations",
                    "SGAS",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            summary = json.loads((root / "out.json").read_text(encoding="utf-8"))
            self.assertEqual(summary["status"], "no_truth")
            self.assertEqual(summary["n_rows"], 0)


if __name__ == "__main__":
    unittest.main()
