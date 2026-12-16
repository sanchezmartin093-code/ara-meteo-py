"""Fast, network-free tests for the zero-budget hindcast skeleton."""

from __future__ import annotations

import csv
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MOCK = ROOT / "tests" / "datos_mock" / "hindcast"


def run(args: list[str], cwd: Path = ROOT) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=cwd,
        text=True,
        capture_output=True,
        check=False,
    )


class TestHindcastCatalog(unittest.TestCase):
    def test_catalog_selftest(self):
        proc = run(["scripts/hindcast_catalog.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_mock_catalog_emits_verified_observations(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            proc = run(
                [
                    "scripts/hindcast_catalog.py",
                    "--catalog",
                    str(MOCK / "events.csv"),
                    "--out-observations",
                    str(out / "observations.csv"),
                    "--out-audit",
                    str(out / "audit.json"),
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            with (out / "observations.csv").open(encoding="utf-8") as fh:
                rows = list(csv.DictReader(fh))
            self.assertEqual(len(rows), 2)
            self.assertEqual({r["station_id"] for r in rows}, {"MOCK1", "MOCK2"})
            self.assertEqual({r["impact_level"] for r in rows}, {"high", "low"})
            audit = json.loads((out / "audit.json").read_text(encoding="utf-8"))
            self.assertEqual(audit["n_verified"], 2)
            self.assertEqual(audit["n_candidates"], 1)
            self.assertEqual(audit["status"], "ok")


class TestHindcastFetch(unittest.TestCase):
    def test_fetch_selftest(self):
        proc = run(["scripts/hindcast_fetch.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_metar_candidates_selftest(self):
        proc = run(["scripts/hindcast_candidates_from_metar.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_gefs_fetch_selftest(self):
        proc = run(["scripts/fetch_gefs_hindcast.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_metar_archive_tidy_selftest(self):
        proc = run(["scripts/build_metar_tidy_from_archive.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_gfs_env_fetch_selftest(self):
        proc = run(["scripts/fetch_gfs_env_hindcast.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_gefs_members_fetch_selftest(self):
        proc = run(["scripts/fetch_gefs_members_hindcast.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_goes_glm_fetch_and_feature_selftests(self):
        proc = run(["scripts/fetch_goes_glm_hindcast.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)
        proc = subprocess.run(["Rscript", "scripts/build_goes_glm_features.R", "--selftest"],
                              cwd=ROOT, text=True, capture_output=True)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_w1_feature_and_blend_selftests(self):
        for script in ("scripts/build_w1_feature_table.R", "scripts/fit_w1_calibrated_blend.R"):
            proc = subprocess.run(["Rscript", script, "--selftest"], cwd=ROOT, text=True, capture_output=True)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("selftest: OK", proc.stdout)

    def test_impacts_selftest(self):
        proc = run(["scripts/hindcast_impacts.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)


class TestHindcastPipeline(unittest.TestCase):
    def test_mock_pipeline_builds_dataset_and_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            proc = run(
                [
                    "scripts/hindcast_run.py",
                    "--catalog",
                    str(MOCK / "events.csv"),
                    "--snapshots-dir",
                    str(MOCK / "snapshots"),
                    "--out-dir",
                    str(out),
                    "--skip-fetch",
                    "--boot",
                    "20",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            manifest = json.loads((out / "run_manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["status"], "ok")
            self.assertEqual(manifest["outputs"]["dataset"]["rows"], 8)
            report = json.loads((out / "verification_report.json").read_text(encoding="utf-8"))
            self.assertIn("overall", report)
            self.assertEqual(report["n_rows"], 8)

    def test_no_snapshot_is_reported_as_insufficient_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            empty = out / "empty_snapshots"
            empty.mkdir()
            proc = run(
                [
                    "scripts/hindcast_run.py",
                    "--catalog",
                    str(MOCK / "events.csv"),
                    "--snapshots-dir",
                    str(empty),
                    "--out-dir",
                    str(out / "run"),
                    "--skip-fetch",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            manifest = json.loads(
                (out / "run" / "run_manifest.json").read_text(encoding="utf-8")
            )
            self.assertEqual(manifest["status"], "insufficient_data")
            self.assertEqual(manifest["reason"], "no_forecast_snapshot_matched")
            self.assertFalse((out / "run" / "verification_report.json").exists())


if __name__ == "__main__":
    unittest.main()
