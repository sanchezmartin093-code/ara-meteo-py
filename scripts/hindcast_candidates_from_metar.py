#!/usr/bin/env python3
"""Generate station-verified hindcast events from METAR/SPECI archives.

This script does not invent impacts. It marks an event ``verified`` when the
station reports a gust at or above the SAP W1 threshold (90 km/h by default),
and leaves ``impact_level`` blank. Impact labels are curated separately in
``datos/hindcast/CANDIDATES.md``.

The batch mode requests all stations together once per month (IEM returns a
``station,valid,metar`` CSV), which avoids per-station rate limits and makes a
four-season, 20-station catalogue practical. Only the row timestamps emitted by
the archive are used; no date is inferred from a filename.

Usage:
    python3 scripts/hindcast_candidates_from_metar.py \
        --start 2022-10-01 --end 2026-03-31 --season-only \
        --stations all \
        --out datos/hindcast/events_w1_2022_2026.csv

    python3 scripts/hindcast_candidates_from_metar.py --selftest

Source: Iowa Environmental Mesonet ASOS archive (public, attribution).
"""

from __future__ import annotations

import argparse
import calendar
import csv
import io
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


def parse_asos_csv(text: str, stations: set[str]) -> dict[str, list[tuple[datetime, float | None, str]]]:
    """Parse IEM's ``station,valid,metar`` CSV into per-station report lists.

    ``valid`` is the archive's authoritative UTC timestamp, so month/year
    boundaries do not need to be inferred from the 4-digit METAR day token.
    """
    out: dict[str, list[tuple[datetime, float | None, str]]] = {
        station: [] for station in stations
    }
    reader = csv.DictReader(
        io.StringIO("\n".join(
            line for line in text.splitlines() if line.strip() and not line.startswith("#")
        ))
    )
    if not reader.fieldnames or "metar" not in reader.fieldnames:
        return out
    for row in reader:
        station = (row.get("station") or "").strip().upper()
        if station not in out:
            continue
        raw = (row.get("metar") or "").strip()
        if not raw or "NIL" in raw.upper():
            continue
        valid = (row.get("valid") or "").strip()
        try:
            stamp = datetime.strptime(valid, "%Y-%m-%d %H:%M").replace(
                tzinfo=timezone.utc
            )
        except ValueError:
            continue
        gust_kmh = None
        wind_match = WIND_RE.search(raw)
        if wind_match and wind_match.group(3):
            gust_kmh = round(int(wind_match.group(3)) * 1.852, 1)
        out[station].append((stamp, gust_kmh, raw))
    for reports in out.values():
        reports.sort(key=lambda item: item[0])
    return out


def batch_metar_url(stations: list[str], start: datetime, end: datetime) -> str:
    params = [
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
        ("format", "onlycomma"),
        ("latlon", "no"),
        ("missing", "M"),
        ("trace", "T"),
        ("direct", "no"),
        ("report_type", "3"),
        ("report_type", "4"),
    ]
    for station in stations:
        params.append(("station", station))
    return f"{ASOS_URL}?{urllib.parse.urlencode(params)}"


SEASON_MONTHS = {10, 11, 12, 1, 2, 3}


def build_rows(
    stations: list[str],
    start: datetime,
    end: datetime,
    threshold_kmh: float,
    max_events: int,
    negatives_per_month: int,
    sleep: float = 1.5,
    season_only: bool = False,
):
    """Build verified positive events and negative controls for all stations.

    One batched HTTP request is made per month. Positive events use the peak
    report per station and 3-hour bin so a single convective system is not
    counted hourly; negative controls are calm reports at 12/18 UTC away from
    the event threshold. All timestamps come from the archive's ``valid``
    column.
    """
    rows = []
    wanted = set(stations)
    for (m_start, m_end) in monthly_ranges(start, end):
        if season_only and m_start.month not in SEASON_MONTHS:
            continue
        url = batch_metar_url(stations, m_start, m_end)
        try:
            text = http_get(url)
        except Exception as exc:
            print(f"{m_start:%Y-%m} batch fetch failed: {exc}", file=sys.stderr)
            continue
        parsed = parse_asos_csv(text, wanted)
        n_events = 0
        for station in stations:
            lat, lon = STATIONS[station]
            reports = parsed.get(station, [])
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
                n_events += 1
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
        print(
            f"hindcast METAR: {m_start:%Y-%m} {len(rows)} cumulative rows, "
            f"{n_events} W1 events this month"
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
    events = cluster_events(reports, 90)
    assert len(events) == 1 and events[0][1] == gust, events
    assert cluster_events(reports, 120) == []
    csv_text = (
        "#DEBUG: header ignored\n"
        "station,valid,metar\n"
        "SGAS,2026-12-09 00:56,SGAS 090056Z 07040G55KT 9999 TSRA BKN020 24/22 Q1006\n"
        "SGES,2026-12-09 01:00,SGES 090100Z 18010G30KT 9999 SCT020 25/22 Q1008\n"
        "UNKNOWN,2026-12-09 01:00,XXXX 090100Z 00000KT CAVOK 20/10 Q1010\n"
    )
    parsed = parse_asos_csv(csv_text, {"SGAS", "SGES"})
    assert len(parsed["SGAS"]) == 1 and parsed["SGAS"][0][1] == round(55 * 1.852, 1)
    assert parsed["SGAS"][0][0] == datetime(2026, 12, 9, 0, 56, tzinfo=timezone.utc)
    assert len(parsed["SGES"]) == 1 and parsed["SGES"][0][1] == round(30 * 1.852, 1)
    assert "UNKNOWN" not in parsed
    assert "station=SGAS" in batch_metar_url(["SGAS", "SGES"], datetime(2026, 12, 1, tzinfo=timezone.utc), datetime(2026, 12, 31, tzinfo=timezone.utc))
    print("hindcast METAR candidates selftest: OK")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate station-verified events from METAR")
    parser.add_argument("--start", default="2026-10-01")
    parser.add_argument("--end", default="2026-12-12")
    parser.add_argument("--stations", default="all", help="'all' or comma-separated ICAO list")
    parser.add_argument("--gust-kmh", type=float, default=90.0, help="SAP W1 default is 90 km/h")
    parser.add_argument("--season-only", action="store_true", help="Only fetch Oct-Mar months")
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
    raw_stations = args.stations.strip().lower()
    if raw_stations == "all":
        stations = list(STATIONS)
    else:
        stations = [s.strip().upper() for s in args.stations.split(",") if s.strip()]
    unknown = [s for s in stations if s not in STATIONS]
    if unknown:
        parser.error(f"unknown stations: {', '.join(unknown)}")

    print(
        f"hindcast METAR batch: {len(stations)} stations "
        f"{start:%Y-%m-%d}..{end:%Y-%m-%d} (W1 ≥ {args.gust_kmh:g} km/h)"
    )
    rows = build_rows(
        stations,
        start,
        end,
        args.gust_kmh,
        args.max_events,
        args.negatives_per_month,
        args.sleep,
        args.season_only,
    )
    write_csv(rows, args.out)
    print(f"hindcast METAR: {len(rows)} rows -> {args.out}")
    if args.merge_into:
        added = merge_into(rows, args.merge_into)
        print(f"hindcast METAR: {added} new rows merged into {args.merge_into}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
