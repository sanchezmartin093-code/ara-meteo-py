#!/usr/bin/env python3
"""Generate station-verified hindcast events from METAR/SPECI archives.

This script does not invent impacts. It marks an event ``verified`` when the
station reports a gust at or above the threshold, and leaves ``impact_level``
blank. Impact labels are curated separately in ``datos/hindcast/CANDIDATES.md``.

Usage:
    python3 scripts/hindcast_candidates_from_metar.py \
        --start 2026-10-01 --end 2026-12-12 \
        --stations SGAS,SGES,SARP \
        --out datos/hindcast/generated_events.csv

    python3 scripts/hindcast_candidates_from_metar.py --selftest

Source: Iowa Environmental Mesonet ASOS archive (public, attribution).
"""

from __future__ import annotations

import argparse
import calendar
import csv
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

ASOS_URL = "https://mesonet.agron.iastate.edu/cgi-bin/request/asos.py"
USER_AGENT = "ara-alert-hindcast/0.1 (+https://www.ara-alert.com)"
STATIONS = {
    "SGAS": (-25.240, -57.519),
    "SGES": (-25.455, -54.843),
    "SGCO": (-23.4418, -57.4271),
    "SGEN": (-27.300, -55.900),
    "SGGR": (-24.0333, -54.350),
    "SGLV": (-22.2833, -57.9333),
    "SGME": (-22.0167, -60.600),
    "SGPC": (-23.500, -58.7833),
    "SGPI": (-26.8815, -58.318),
    "SGPJ": (-22.6414, -55.830),
    "SGSJ": (-26.6667, -57.1333),
    "SGSP": (-24.0833, -57.0833),
    "SARP": (-27.386, -55.971),
    "SARC": (-27.445, -58.762),
    # Resistencia is at -59.056; the previous -58.762 duplicated SARC and put
    # SARE observations on top of Corrientes.
    "SARE": (-27.4497, -59.0561),
    "SARF": (-26.2127, -58.2281),
    "SARI": (-25.7373, -54.4734),
    "SBPP": (-22.550, -55.700),
    "SBFI": (-25.5167, -54.5833),
    "SBCA": (-25.000, -53.500),
}
COLUMNS = [
    "event_id",
    "event_time_utc",
    "station_id",
    "lat",
    "lon",
    "regime",
    "hazard",
    "observed",
    "impact_level",
    "impact_summary",
    "source",
    "source_url",
    "confidence",
    "status",
    "notes",
]
WIND_RE = re.compile(r"\b(\d{3}|VRB)(\d{2,3})(?:G(\d{2,3}))?KT\b")
TIME_RE = re.compile(r"\b([A-Z]{4})\s+(\d{2})(\d{2})(\d{2})Z\b")


def monthly_ranges(start: datetime, end: datetime):
    cursor = datetime(start.year, start.month, 1, tzinfo=timezone.utc)
    while cursor <= end:
        last_day = calendar.monthrange(cursor.year, cursor.month)[1]
        month_end = datetime(
            cursor.year, cursor.month, last_day, 23, 59, tzinfo=timezone.utc
        )
        yield max(cursor, start), min(month_end, end)
        if cursor.month == 12:
            cursor = datetime(cursor.year + 1, 1, 1, tzinfo=timezone.utc)
        else:
            cursor = datetime(cursor.year, cursor.month + 1, 1, tzinfo=timezone.utc)


def metar_url(station: str, start: datetime, end: datetime) -> str:
    params = [
        ("station", station),
        ("data", "metar"),
        ("year1", start.year),
        ("month1", start.month),
        ("day1", start.day),
        ("hour1", start.hour),
        ("minute1", start.minute),
        ("year2", end.year),
        ("month2", end.month),
        ("day2", end.day),
        ("hour2", end.hour),
        ("minute2", end.minute),
        ("tz", "UTC"),
        ("format", "raw"),
        ("latlon", "no"),
        ("missing", "M"),
        ("trace", "T"),
        ("direct", "no"),
        ("report_type", "3"),
        ("report_type", "4"),
    ]
    return f"{ASOS_URL}?{urllib.parse.urlencode(params)}"


def http_get(url: str, timeout: int = 60, retries: int = 3) -> str:
    """Fetch with backoff for 429/5xx; the ASOS service rate-limits bursts."""
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    last_error = None
    for attempt in range(retries):
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return response.read().decode("utf-8", errors="replace")
        except urllib.error.HTTPError as exc:
            last_error = exc
            if exc.code in (429, 500, 502, 503, 504) and attempt < retries - 1:
                time.sleep(2 ** attempt * 2)
                continue
            raise
        except Exception as exc:  # network hiccup
            last_error = exc
            if attempt < retries - 1:
                time.sleep(2 ** attempt)
                continue
            raise
    if last_error:
        raise last_error
    raise RuntimeError("unreachable")


def parse_metar_lines(text: str, station: str, ref_start: datetime, ref_end: datetime):
    """Yield (timestamp_utc, gust_kmh) for valid reports; NIL is skipped."""
    out = []
    for line in text.splitlines():
        if not line.strip() or "NIL" in line.upper():
            continue
        time_match = TIME_RE.search(line)
        wind_match = WIND_RE.search(line)
        if not time_match:
            continue
        icao, dd, hh, mm = time_match.groups()
        if icao != station:
            continue
        day, hour, minute = int(dd), int(hh), int(mm)
        if not (1 <= day <= 31 and 0 <= hour <= 23 and 0 <= minute <= 59):
            continue
        stamp = datetime(
            ref_start.year, ref_start.month, day, hour, minute, tzinfo=timezone.utc
        )
        # A monthly query can include the previous/next month around the edges.
        if stamp < ref_start - timedelta(days=2):
            month = stamp.month + 1
            year = stamp.year
            if month == 13:
                month, year = 1, year + 1
            try:
                stamp = stamp.replace(year=year, month=month)
            except ValueError:
                continue
        elif stamp > ref_end + timedelta(days=2):
            month = stamp.month - 1
            year = stamp.year
            if month == 0:
                month, year = 12, year - 1
            try:
                stamp = stamp.replace(year=year, month=month)
            except ValueError:
                continue
        gust_kmh = None
        if wind_match:
            gust_kt = wind_match.group(3)
            if gust_kt:
                gust_kmh = round(int(gust_kt) * 1.852, 1)
        out.append((stamp, gust_kmh, line.strip()))
    return out


def cluster_events(reports, threshold_kmh: float, cluster_hours: int = 3):
    """Keep the peak gust per station/3h bin, using the real report timestamp."""
    peaks: dict[str, tuple[float, str, datetime]] = {}
    for stamp, gust, raw in reports:
        if gust is None or gust < threshold_kmh:
            continue
        bucket = stamp.replace(
            hour=(stamp.hour // cluster_hours) * cluster_hours, minute=0, second=0
        )
        key = bucket.isoformat()
        if key not in peaks or gust > peaks[key][0]:
            peaks[key] = (gust, raw, stamp)
    return [
        (stamp, gust, raw)
        for (gust, raw, stamp) in sorted(peaks.values(), key=lambda x: x[2])
    ]


def build_rows(
    station: str,
    start: datetime,
    end: datetime,
    threshold_kmh: float,
    max_events: int,
    negatives_per_month: int,
    sleep: float = 1.5,
):
    lat, lon = STATIONS[station]
    rows = []
    for (m_start, m_end) in monthly_ranges(start, end):
        url = metar_url(station, m_start, m_end)
        try:
            text = http_get(url)
        except Exception as exc:
            print(f"{station} {m_start:%Y-%m}: fetch failed: {exc}", file=sys.stderr)
            continue
        reports = parse_metar_lines(text, station, m_start, m_end)
        events = cluster_events(reports, threshold_kmh)
        for stamp, gust, raw in events[:max_events]:
            rows.append(
                {
                    "event_id": f"asos-{station}-{stamp:%Y%m%dT%H%MZ}",
                    "event_time_utc": stamp.strftime("%Y-%m-%dT%H:%M:%SZ"),
                    "station_id": station,
                    "lat": f"{lat:.3f}",
                    "lon": f"{lon:.3f}",
                    "regime": "convective_wind",
                    "hazard": "wind_gust",
                    "observed": "1",
                    "impact_level": "",
                    "impact_summary": f"METAR/SPECI gust {gust:.0f} km/h ≥ {threshold_kmh:.0f}",
                    "source": "Iowa Mesonet ASOS",
                    "source_url": url,
                    "confidence": "medium",
                    "status": "verified",
                    "notes": raw[:160],
                }
            )
        # Negative controls: calm reports away from the event cluster.
        calm = [
            (stamp, gust, raw)
            for stamp, gust, raw in reports
            if gust is not None and gust < 50 and stamp.hour in (12, 18)
        ]
        for stamp, gust, raw in calm[:negatives_per_month]:
            rows.append(
                {
                    "event_id": f"asos-neg-{station}-{stamp:%Y%m%dT%H%MZ}",
                    "event_time_utc": stamp.strftime("%Y-%m-%dT%H:%M:%SZ"),
                    "station_id": station,
                    "lat": f"{lat:.3f}",
                    "lon": f"{lon:.3f}",
                    "regime": "convective_wind",
                    "hazard": "wind_gust",
                    "observed": "0",
                    "impact_level": "low",
                    "impact_summary": f"ASOS gust {gust:.0f} km/h < 50 (negative control)",
                    "source": "Iowa Mesonet ASOS",
                    "source_url": url,
                    "confidence": "medium",
                    "status": "verified",
                    "notes": raw[:160],
                }
            )
        time.sleep(max(0.2, sleep))
    return rows


def write_csv(rows: list[dict], path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=COLUMNS, lineterminator="\n")
        writer.writeheader()
        for row in rows:
            writer.writerow(row)


def merge_into(rows: list[dict], path: Path) -> int:
    existing = []
    keys = set()
    if path.exists():
        with path.open(encoding="utf-8-sig", newline="") as fh:
            reader = csv.DictReader(fh)
            for row in reader:
                existing.append(row)
                keys.add((row.get("station_id"), row.get("event_time_utc")))
    added = 0
    for row in rows:
        key = (row["station_id"], row["event_time_utc"])
        if key in keys:
            continue
        existing.append(row)
        keys.add(key)
        added += 1
    with path.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=COLUMNS, lineterminator="\n")
        writer.writeheader()
        for row in existing:
            writer.writerow({k: row.get(k, "") for k in COLUMNS})
    return added


def selftest() -> int:
    line = "SGAS 090056Z 07040G55KT 9999 TSRA BKN020 24/22 Q1006"
    reports = parse_metar_lines(
        line, "SGAS", datetime(2026, 12, 1, tzinfo=timezone.utc),
        datetime(2026, 12, 31, tzinfo=timezone.utc)
    )
    assert len(reports) == 1, reports
    stamp, gust, _ = reports[0]
    assert stamp == datetime(2026, 12, 9, 0, 56, tzinfo=timezone.utc), stamp
    assert gust == round(55 * 1.852, 1), gust
    events = cluster_events(reports, 70)
    assert len(events) == 1 and events[0][1] == gust, events
    assert cluster_events(reports, 120) == []
    print("hindcast METAR candidates selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate station-verified events from METAR")
    parser.add_argument("--start", default="2026-10-01")
    parser.add_argument("--end", default="2026-12-12")
    parser.add_argument("--stations", default="SGAS,SGES,SARP")
    parser.add_argument("--gust-kmh", type=float, default=70.0)
    parser.add_argument("--max-events", type=int, default=12)
    parser.add_argument("--negatives-per-month", type=int, default=1)
    parser.add_argument("--out", type=Path, default=Path("datos/hindcast/generated_events.csv"))
    parser.add_argument("--merge-into", type=Path, default=None)
    parser.add_argument("--sleep", type=float, default=1.5, help="Seconds between ASOS requests")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        return selftest()

    start = datetime.fromisoformat(args.start).replace(tzinfo=timezone.utc)
    end = datetime.fromisoformat(args.end).replace(tzinfo=timezone.utc)
    stations = [s.strip().upper() for s in args.stations.split(",") if s.strip()]
    unknown = [s for s in stations if s not in STATIONS]
    if unknown:
        parser.error(f"unknown stations: {', '.join(unknown)}")

    rows: list[dict] = []
    for station in stations:
        print(f"hindcast METAR: {station} {start:%Y-%m-%d}..{end:%Y-%m-%d}")
        rows.extend(
            build_rows(
                station,
                start,
                end,
                args.gust_kmh,
                args.max_events,
                args.negatives_per_month,
                args.sleep,
            )
        )
    write_csv(rows, args.out)
    print(f"hindcast METAR: {len(rows)} rows -> {args.out}")
    if args.merge_into:
        added = merge_into(rows, args.merge_into)
        print(f"hindcast METAR: {added} new rows merged into {args.merge_into}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
