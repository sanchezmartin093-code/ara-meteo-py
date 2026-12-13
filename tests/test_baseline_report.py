"""Network-free tests for the frozen hindcast baseline report."""

from __future__ import annotations

import csv
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPORT = ROOT / "datos" / "hindcast" / "verification_report.json"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


class TestBaselineReport(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/build_baseline_report.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_packages_real_report_without_freezing(self) -> None:
        if not REPORT.exists():
            self.skipTest("hindcast verification report is not present")
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "baseline_report.json"
            proc = run(
                [
                    "scripts/build_baseline_report.py",
                    "--out",
                    str(out),
                    "--no-freeze",
                ]
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            payload = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema"], "ara-alert/baseline-report/v1")
            self.assertEqual(payload["status"], "hindcast_descriptive_baseline")
            self.assertFalse(payload["is_skill_claim"])
            self.assertEqual(payload["counts"]["rows"], 35)
            self.assertEqual(payload["counts"]["positives"], 20)
            self.assertEqual(payload["metrics"]["pod"], 0)
            self.assertEqual(payload["metrics"]["far"], 1)
            self.assertEqual(len(payload["caveats"]), 5)
            self.assertIn("dataset", payload["source"])
            self.assertIn("dataset_audit", payload["source"])
            self.assertIn("report", payload["source"])
            self.assertIn("catalog", payload["source"])
            self.assertEqual(payload["partition"]["status"], "ok")
            self.assertEqual(payload["partition"]["rows_with_verification_cell_id"], 35)
            self.assertEqual(payload["partition"]["by_split"]["train"]["rows"], 20)

    def test_frozen_baseline_manifest_is_consistent(self) -> None:
        frozen = ROOT / "auditoria" / "fase0_linea_base" / "2026-12-13_baseline"
        manifest_path = frozen / "MANIFEST.json"
        if not manifest_path.exists():
            self.skipTest("frozen baseline is not present")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(manifest["schema"], "ara-alert/baseline-freeze/v1")
        self.assertFalse(manifest["is_skill_claim"])
        self.assertEqual(manifest["counts"]["rows"], 35)
        self.assertEqual(manifest["counts"]["events"], 33)
        self.assertEqual(manifest["partition"]["status"], "ok")
        self.assertIn("verification_dataset_audit_json", manifest["copies"])
        for name, entry in manifest["copies"].items():
            path = ROOT / entry["path"]
            self.assertTrue(path.exists(), name)
            import hashlib

            self.assertEqual(entry["sha256"], hashlib.sha256(path.read_bytes()).hexdigest(), name)

        dataset = ROOT / manifest["copies"]["verification_dataset_csv"]["path"]
        with dataset.open(encoding="utf-8-sig", newline="") as fh:
            rows = list(csv.DictReader(fh))
        self.assertEqual(len(rows), 35)
        self.assertTrue(all(row["verification_cell_id"] for row in rows))
        self.assertEqual({row["split"] for row in rows}, {"train", "validation", "test"})

        audit = json.loads(
            (ROOT / manifest["copies"]["verification_dataset_audit_json"]["path"]).read_text(
                encoding="utf-8"
            )
        )
        self.assertEqual(audit["splits"]["status"], "ok")
        self.assertFalse(audit["splits"]["leakage"]["event_in_multiple_splits"])
        self.assertFalse(audit["splits"]["leakage"]["timestamp_in_multiple_splits"])

    def test_missing_report_fails_cleanly(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            proc = run(
                [
                    "scripts/build_baseline_report.py",
                    "--report",
                    str(Path(tmp) / "missing.json"),
                    "--out",
                    str(Path(tmp) / "out.json"),
                    "--no-freeze",
                ]
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("missing input", proc.stderr)


if __name__ == "__main__":
    unittest.main()
