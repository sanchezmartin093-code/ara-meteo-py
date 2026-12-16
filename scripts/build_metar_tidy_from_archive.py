#!/usr/bin/env python3
"""Build a tidy METAR CSV from archived raw METAR/SPECI snapshots.

Reads ``metar_YYYYMMDD_HHMMSSZ.txt`` files written under ``datos/archive/surface``
and emits the columns consumed by ``scripts/validate_ecmwf_stations.R``:
icao,time_utc,temp_c,qnh_hpa,gust_kt,wind_kt,wind_dir_deg,nil.

The timestamp parser uses the METAR day-of-month token plus the archive file's
reference date; observations are deduplicated by (icao, time_utc). Missing
values are blank, never zero.

Usage:
    python3 scripts/build_metar_tidy_from_archive.py \
        --dir datos/archive/surface \
        --out datos/outputs/metar_tidy_archive.csv
    python3 scripts/build_metar_tidy_from_archive.py --selftest
"""

from __future__ import annotations

import argparse
import calendar
import csv
import re
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

FNAME_RE = re.compile(r"metar_(\d{8})_(\d{6})Z\.txt$")
WIND_RE = re.compile(r"\b(\d{3}|VRB)(\d{2,3})(?:G(\d{2,3}))?KT\b")
TIME_RE = re.compile(r"\b(\d{2})(\d{2})(\d{2})Z\b")
TEMP_RE = re.compile(r"(?<!\d)(M?\d{2})/(M?\d{2})(?!\d)")
QNH_RE = re.compile(r"Q(\d{4})")
FIELDS = ["icao", "time_utc", "temp_c", "qnh_hpa", "gust_kt", "wind_kt", "wind_dir_deg", "nil"]


def shift_month(year: int, month: int, delta: int) -> tuple[int, int]:
    idx = year * 12 + (month - 1) + delta
    return idx // 12, idx % 12 + 1


def parse_obs_time(day: int, hour: int, minute: int, ref: datetime) -> datetime | None:
    if not (1 <= day <= 31 and 0 <= hour <= 23 and 0 <= minute <= 59):
        return None
    y, m = ref.year, ref.month
    for delta in (0, -1, 1):
        yy, mm = shift_month(y, m, delta)
        max_day = calendar.monthrange(yy, mm)[1]
        if day > max_day:
            continue
        candidate = datetime(yy, mm, day, hour, minute, tzinfo=timezone.utc)
        if abs((candidate - ref).total_seconds()) <= 20 * 86400:
            return candidate
    return None


def parse_line(line: str, ref: datetime) -> dict | None:
    raw = line.strip()
    if not raw:
        return None
    tokens = raw.split()
    if not tokens or tokens[0] not in {"METAR", "SPECI"}:
        return None
    icao = None
    for tok in tokens[1:4]:
        if len(tok) == 4 and tok.isalpha() and tok != "COR":
            icao = tok.upper()
            break
    if not icao:
        return None
    tmatch = TIME_RE.search(raw)
    if not tmatch:
        return None
    when = parse_obs_time(int(tmatch.group(1)), int(tmatch.group(2)), int(tmatch.group(3)), ref)
    if when is None:
        return None
    is_nil = "NIL" in raw.upper()
    wind_match = WIND_RE.search(raw)
    wind_kt = gust_kt = wind_dir = None
    if wind_match:
        direction = wind_match.group(1)
        wind_dir = None if direction == "VRB" else float(direction)
        wind_kt = float(wind_match.group(2))
        if wind_match.group(3):
            gust_kt = float(wind_match.group(3))
    temp_match = TEMP_RE.search(raw)
    temp_c = None
    if temp_match and not is_nil:
        temp_c = float(temp_match.group(1).replace("M", "-"))
    qnh_match = QNH_RE.search(raw)
    qnh_hpa = float(qnh_match.group(1)) if qnh_match and not is_nil else None
    return {
        "icao": icao,
        "time_utc": when.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "temp_c": "" if temp_c is None else temp_c,
        "qnh_hpa": "" if qnh_hpa is None else qnh_hpa,
        "gust_kt": "" if gust_kt is None else gust_kt,
        "wind_kt": "" if wind_kt is None else wind_kt,
        "wind_dir_deg": "" if wind_dir is None else wind_dir,
        "nil": 1 if is_nil else 0,
    }


def build_archive_csv(directory: Path, out: Path, pattern: str = "metar_*.txt") -> int:
    rows: dict[tuple[str, str], dict] = {}
    files = sorted(directory.glob(pattern))
    if not files:
        raise FileNotFoundError(f"no archive files matching {pattern} in {directory}")
    for path in files:
        match = FNAME_RE.search(path.name)
        ref = None
        if match:
            try:
                ref = datetime.strptime(match.group(1) + match.group(2), "%Y%m%d%H%M%S").replace(
                    tzinfo=timezone.utc
                )
            except ValueError:
                ref = None
        if ref is None:
            ref = datetime.fromtimestamp(path.stat().st_mtime, timezone.utc)
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            row = parse_line(line, ref)
            if row:
                rows[(row["icao"], row["time_utc"])] = row
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=FIELDS, lineterminator="\n")
        writer.writeheader()
        for key in sorted(rows):
            writer.writerow(rows[key])
    return len(rows)


def selftest() -> int:
    ref = datetime(2026, 12, 15, 18, 0, tzinfo=timezone.utc)
    row = parse_line("METAR SGAS 151800Z 18010G25KT 9999 SCT020 25/22 Q1008", ref)
    assert row and row["icao"] == "SGAS" and row["time_utc"] == "2026-12-15T18:00:00Z", row
    assert row["wind_kt"] == 10.0 and row["gust_kt"] == 25.0 and row["qnh_hpa"] == 1008.0, row
    assert row["wind_dir_deg"] == 180.0 and row["temp_c"] == 25.0, row
    glued = parse_line("METAR SGES 151800Z 00000KT 9999 SCT015 24/20Q1011", ref)
    assert glued and glued["temp_c"] == 24.0 and glued["qnh_hpa"] == 1011.0, glued
    vrb = parse_line("SPECI SARI 151830Z VRB03KT 0800 FG OVC002 21/21 Q1014", ref)
    assert vrb and vrb["wind_dir_deg"] == "" and vrb["wind_kt"] == 3.0, vrb
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "metar_20261215_180000Z.txt").write_text(
            "#comment\nMETAR SGAS 151800Z 18010KT 9999 25/22 Q1008\n", encoding="utf-8"
        )
        out = root / "tidy.csv"
        assert build_archive_csv(root, out) == 1
        assert "SGAS,2026-12-15T18:00:00Z" in out.read_text(encoding="utf-8")
    print("build_metar_tidy_from_archive selftest: OK")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", type=Path, default=Path("datos/archive/surface"))
    parser.add_argument("--out", type=Path, default=Path("datos/outputs/metar_tidy_archive.csv"))
    parser.add_argument("--pattern", default="metar_*.txt")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args(argv)
    if args.selftest:
        return selftest()
    try:
        n = build_archive_csv(args.dir, args.out, args.pattern)
    except Exception as exc:
        print(f"build_metar_tidy_from_archive: {exc}", file=sys.stderr)
        return 1
    print(f"metar tidy archive: {n} rows -> {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
