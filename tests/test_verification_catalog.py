"""Network-free tests for the versioned verification-cell catalog."""

from __future__ import annotations

import csv
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "build_verification_catalog.py"


def run(args: list[str]) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, *args],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


def build(out_dir: Path, generated_utc: str = "2026-12-13T00:00:00Z") -> dict:
    proc = run(
        [
            "scripts/build_verification_catalog.py",
            "--out-dir",
            str(out_dir),
            "--generated-utc",
            generated_utc,
        ]
    )
    if proc.returncode != 0:
        raise AssertionError(proc.stderr)
    return json.loads((out_dir / "catalog_manifest.json").read_text(encoding="utf-8"))


def read_cells(path: Path) -> list[dict]:
    with path.open(encoding="utf-8-sig", newline="") as fh:
        return list(csv.DictReader(fh))


class TestVerificationCatalog(unittest.TestCase):
    def test_selftest(self) -> None:
        proc = run(["scripts/build_verification_catalog.py", "--selftest"])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("selftest: OK", proc.stdout)

    def test_builds_expected_contract(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            manifest = build(out)
            self.assertEqual(manifest["schema"], "ara-alert/verification-catalog/v1")
            self.assertGreater(manifest["counts"]["verification_cells"], 0)
            self.assertEqual(manifest["counts"]["subbasin_anchors"], 14)
            self.assertEqual(manifest["counts"]["targets"], 101)

            cells = read_cells(out / "verification_cells.csv")
            self.assertEqual(len(cells), manifest["counts"]["verification_cells"])
            ids = [row["verification_cell_id"] for row in cells]
            self.assertEqual(len(ids), len(set(ids)), "cell ids must be unique")
            self.assertTrue(all(row["target_count"].isdigit() for row in cells))

            all_targets = {
                target
                for row in cells
                for target in row["target_ids"].split(";")
            }
            self.assertIn("dept:ASU", all_targets)
            self.assertIn("station:SGAS", all_targets)
            self.assertIn("station:SGES", all_targets)
            self.assertIn("station:SBCA", all_targets)
            self.assertIn("subbasin:R1", all_targets)
            self.assertNotIn("station:PWS-EXAMPLE-01", all_targets)

            for row in cells:
                self.assertEqual(len(row["verification_cell_id"]), len("vc10km_S25.240_W57.519"))
                self.assertLess(float(row["box_west"]), float(row["lon"]))
                self.assertGreater(float(row["box_east"]), float(row["lon"]))
                self.assertLess(float(row["box_south"]), float(row["lat"]))
                self.assertGreater(float(row["box_north"]), float(row["lat"]))
                self.assertGreaterEqual(int(row["grid_row"]), 0)
                self.assertLess(int(row["grid_row"]), 165)
                self.assertGreaterEqual(int(row["grid_col"]), 0)
                self.assertLess(int(row["grid_col"]), 165)

            sub = read_cells(out / "subbasin_anchors.csv")
            self.assertEqual(
                [row["subbasin_id"] for row in sub],
                [f"R{i}" for i in range(1, 15)],
            )
            self.assertTrue(all(row["geometry_type"] == "anchor_point" for row in sub))
            self.assertTrue(all(row["status"].startswith("provisional_anchor") for row in sub))

            geojson = json.loads((out / "verification_cells.geojson").read_text(encoding="utf-8"))
            self.assertEqual(len(geojson["features"]), len(cells))
            ring = geojson["features"][0]["geometry"]["coordinates"][0]
            self.assertEqual(ring[0], ring[-1])
            self.assertEqual(len(ring), 5)

    def test_deterministic_with_pinned_timestamp(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            a = Path(tmp) / "a"
            b = Path(tmp) / "b"
            ma = build(a, "2026-12-13T00:00:00Z")
            mb = build(b, "2026-12-13T00:00:00Z")
            for key in ma["outputs"]:
                self.assertEqual(ma["outputs"][key]["sha256"], mb["outputs"][key]["sha256"], key)
            for name in [
                "verification_cells.csv",
                "verification_cells.geojson",
                "subbasin_anchors.csv",
                "subbasin_anchors.geojson",
            ]:
                self.assertEqual(
                    (a / name).read_bytes(),
                    (b / name).read_bytes(),
                    f"{name} must be deterministic",
                )

    def test_committed_catalog_matches_sources(self) -> None:
        committed_path = ROOT / "datos" / "static" / "verification_catalog" / "catalog_manifest.json"
        if not committed_path.exists():
            self.skipTest("committed catalog is not present")
        committed = json.loads(committed_path.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            rebuilt = build(Path(tmp), committed["generated_utc"])
        for key in ["verification_cells_csv", "verification_cells_geojson", "subbasin_anchors_csv", "subbasin_anchors_geojson"]:
            self.assertEqual(
                committed["outputs"][key]["sha256"],
                rebuilt["outputs"][key]["sha256"],
                f"{key} is stale; run `make catalog`",
            )

    def test_manifest_hashes_match_outputs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            manifest = build(out)
            for key, entry in manifest["outputs"].items():
                # The manifest paths are relative to ROOT or absolute for a temp
                # output dir; the file name identifies the generated copy.
                path = out / Path(entry["path"]).name
                self.assertTrue(path.exists(), key)
                import hashlib

                digest = hashlib.sha256(path.read_bytes()).hexdigest()
                self.assertEqual(entry["sha256"], digest, key)


if __name__ == "__main__":
    unittest.main()
