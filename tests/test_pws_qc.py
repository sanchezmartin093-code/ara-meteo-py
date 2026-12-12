"""Fast tests for the zero-budget PWS registry and QC gate."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class TestPwsQc(unittest.TestCase):
    def test_selftest(self):
        proc = subprocess.run(
            [sys.executable, "scripts/pws_qc.py", "--selftest"],
            cwd=ROOT,
            text=True,
            capture_output=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_example_registry_and_readings(self):
        proc = subprocess.run(
            [
                sys.executable,
                "scripts/pws_qc.py",
                "--registry",
                "datos/pws/stations.csv",
                "--readings",
                "datos/pws/readings.example.csv",
                "--out",
                "/tmp/pws_qc_test.csv",
                "--audit-out",
                "/tmp/pws_qc_test.json",
            ],
            cwd=ROOT,
            text=True,
            capture_output=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("pws qc:", proc.stdout)


if __name__ == "__main__":
    unittest.main()
