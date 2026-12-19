#!/usr/bin/env python3
"""fetch_dmh_rain_history.py — Public DMH daily precipitation history.

Fetches the public DMH endpoint documented by the official site:

  https://www.meteorologia.gov.py/precipitacion-automatica/data.php?fecha=YYYY-MM-DD

and station metadata from:

  https://meteorologia.gov.py/emas/data.json

For each documented raudal event in datos/raudal/real_events.csv it finds the
nearest DMH station reporting precipitation on that date and records the daily
accumulation and occurrence window. This is **historical rainfall context**,
not a 10-minute burst archive and not verified impact truth; it must never be
used as a formal calibration target.

Outputs:
  datos/raudal/dmh_stations.csv
  datos/raudal/event_daily_rain.csv
  datos/outputs/raudal_event_rain_report.json
  web/public/data/raudal_event_rain_report.json
  datos/archive/dmh_daily_precip/  (gitignored raw JSON cache)

Usage:
  python3 scripts/fetch_dmh_rain_history.py
  python3 scripts/fetch_dmh_rain_history.py --refresh
  python3 scripts/fetch_dmh_rain_history.py --selftest
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EVENTS = ROOT / "datos" / "raudal" / "real_events.csv"
STATIONS_OUT = ROOT / "datos" / "raudal" / "dmh_stations.csv"
OUT_CSV = ROOT / "datos" / "raudal" / "event_daily_rain.csv"
OUT_JSON = ROOT / "datos" / "outputs" / "raudal_event_rain_report.json"
WEB_JSON = ROOT / "web" / "public" / "data" / "raudal_event_rain_report.json"
CACHE_DIR = ROOT / "datos" / "archive" / "dmh_daily_precip"

PRECIP_URL = "https://www.meteorologia.gov.py/precipitacion-automatica/data.php?fecha={date}"
METADATA_URL = "https://meteorologia.gov.py/emas/data.json"
USER_AGENT = "ara-alert-research/0.1 (verification; contact ara-alert.com)"

LOCALITY_POINTS = [
    ("Ciudad del Este", -54.61, -25.51),
    ("San Lorenzo / Fernando de la Mora", -57.53, -25.33),
    ("Asunción / San Pablo", -57.65, -25.31),
    ("Asunción / Obrero-Santa Ana", -57.64, -25.30),
    ("Asunción / Varadero", -57.60, -25.33),
    ("Asunción / Corredor Botánico", -57.57, -25.30),
    ("Asunción / Santísima Trinidad", -57.59, -25.26),
    ("Gran Asunción", -57.58, -25.30),
    ("Asunción / Central", -57.635, -25.282),
    ("Asunción / metro", -57.635, -25.282),
    ("Asunción", -57.635, -25.282),
    ("Luque", -57.49, -25.24),
    ("Lambaré", -57.624, -25.344),
    ("San Lorenzo", -57.5176, -25.3362),
    ("Ñemby", -57.535, -25.394),
]

CSV_FIELDS = [
    "event_id",
    "event_date",
    "locality",
    "impact_level",
    "source",
    "approx_lat",
    "approx_lon",
    "station_code",
    "station_name",
    "department",
    "station_lat",
    "station_lon",
    "distance_km",
    "daily_rain_mm",
    "first_occurrence",
    "last_occurrence",
    "stations_with_rain_within_25km",
    "max_rain_within_25km_mm",
    "stations_with_data",
    "status",
]


def haversine_km(lon0: float, lat0: float, lon1: float, lat1: float) -> float:
    r = 6371.0088
    p0 = math.radians(lat0)
    p1 = math.radians(lat1)
    dp = math.radians(lat1 - lat0)
    dl = math.radians(lon1 - lon0)
    a = math.sin(dp / 2) ** 2 + math.cos(p0) * math.cos(p1) * math.sin(dl / 2) ** 2
    return 2 * r * math.asin(min(1.0, math.sqrt(a)))


def locality_point(locality: str) -> tuple[float, float]:
    text = (locality or "").strip()
    for name, lon, lat in LOCALITY_POINTS:
        if text == name or name in text:
            return lat, lon
    return -25.282, -57.635


def fetch_json(url: str, path: Path, refresh: bool = False, timeout: int = 35):
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists() and not refresh:
        try:
            return json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            pass
    last_error = None
    for attempt in range(3):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
            with urllib.request.urlopen(request, timeout=timeout) as response:
                raw = response.read()
            payload = json.loads(raw.decode("utf-8"))
            path.write_bytes(raw)
            return payload
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as error:
            last_error = error
            time.sleep(0.5 * (attempt + 1))
    raise RuntimeError(f"failed to fetch {url}: {last_error}")


def load_station_metadata(refresh: bool) -> dict[str, dict]:
    payload = fetch_json(METADATA_URL, CACHE_DIR / "emas_metadata.json", refresh)
    stations = payload.get("estaciones") or {}
    by_code: dict[str, dict] = {}
    rows = []
    for code, item in stations.items():
        meta = item.get("metadatos") or {}
        station_code = str(meta.get("codigo") or code).strip()
        lon = meta.get("longitud")
        lat = meta.get("latitud")
        try:
            lon = float(lon)
            lat = float(lat)
        except (TypeError, ValueError):
            continue
        if not (-90 <= lat <= 90 and -180 <= lon <= 180):
            continue
        record = {
            "code": station_code,
            "code_omm": meta.get("codigo_omm") or "",
            "name": meta.get("nombre") or station_code,
            "city": meta.get("ciudad") or "",
            "department": meta.get("departamento") or "",
            "lat": lat,
            "lon": lon,
        }
        by_code[station_code] = record
        rows.append(record)
    rows.sort(key=lambda r: r["code"])
    STATIONS_OUT.parent.mkdir(parents=True, exist_ok=True)
    with STATIONS_OUT.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(
            handle,
            fieldnames=["code", "code_omm", "name", "city", "department", "lat", "lon"],
        )
        writer.writeheader()
        writer.writerows(rows)
    return by_code


def build_event_rows(
    events: list[dict],
    daily_by_date: dict[str, list[dict]],
    stations: dict[str, dict],
) -> list[dict]:
    rows = []
    for event in events:
        date = event["event_date"]
        lat, lon = locality_point(event.get("locality", ""))
        records = daily_by_date.get(date) or []
        candidates = []
        for record in records:
            code = str(record.get("dmh_code") or "").strip()
            station = stations.get(code)
            if station is None:
                continue
            try:
                rain = float(record.get("value"))
            except (TypeError, ValueError):
                continue
            if not math.isfinite(rain) or rain < 0:
                continue
            distance = haversine_km(lon, lat, station["lon"], station["lat"])
            candidates.append((distance, station, record, rain))
        candidates.sort(key=lambda item: item[0])
        nearby = [item for item in candidates if item[0] <= 25.0]
        if not candidates:
            rows.append(
                {
                    "event_id": event["event_id"],
                    "event_date": date,
                    "locality": event.get("locality", ""),
                    "impact_level": event.get("impact_level", ""),
                    "source": event.get("source", ""),
                    "approx_lat": round(lat, 4),
                    "approx_lon": round(lon, 4),
                    "station_code": "",
                    "station_name": "",
                    "department": "",
                    "station_lat": "",
                    "station_lon": "",
                    "distance_km": "",
                    "daily_rain_mm": "",
                    "first_occurrence": "",
                    "last_occurrence": "",
                    "stations_with_rain_within_25km": 0,
                    "max_rain_within_25km_mm": "",
                    "stations_with_data": sum(
                        1
                        for r in records
                        if r.get("value") is not None
                    ),
                    "status": "no_station_data",
                }
            )
            continue
        distance, station, record, rain = candidates[0]
        rows.append(
            {
                "event_id": event["event_id"],
                "event_date": date,
                "locality": event.get("locality", ""),
                "impact_level": event.get("impact_level", ""),
                "source": event.get("source", ""),
                "approx_lat": round(lat, 4),
                "approx_lon": round(lon, 4),
                "station_code": station["code"],
                "station_name": station["name"],
                "department": station["department"],
                "station_lat": round(station["lat"], 5),
                "station_lon": round(station["lon"], 5),
                "distance_km": round(distance, 1),
                "daily_rain_mm": round(rain, 1),
                "first_occurrence": record.get("first_occurrence") or "",
                "last_occurrence": record.get("last_occurrence") or "",
                "stations_with_rain_within_25km": sum(
                    1 for item in nearby if item[3] > 0
                ),
                "max_rain_within_25km_mm": (
                    round(max(item[3] for item in nearby), 1) if nearby else ""
                ),
                "stations_with_data": sum(
                    1 for r in records if r.get("value") is not None
                ),
                "status": "public_dmh_daily_station",
            }
        )
    rows.sort(key=lambda r: r["event_id"])
    return rows


def build_report(rows: list[dict], dates_ok: list[str], dates_failed: list[str]) -> dict:
    matched = [r for r in rows if r["status"] == "public_dmh_daily_station"]
    rains = sorted(float(r["daily_rain_mm"]) for r in matched if r["daily_rain_mm"] != "")
    top = sorted(
        matched,
        key=lambda r: float(r["daily_rain_mm"] or 0),
        reverse=True,
    )[:10]
    by_level: dict[str, list[float]] = {}
    for row in matched:
        by_level.setdefault(row["impact_level"] or "unknown", []).append(
            float(row["daily_rain_mm"])
        )
    by_impact_level = {}
    for level in sorted(by_level):
        values = sorted(by_level[level])
        by_impact_level[level] = {
            "n": len(values),
            "median_mm": values[len(values) // 2],
            "max_mm": max(values),
            "events_ge_20mm": sum(1 for v in values if v >= 20.0),
        }
    return {
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "status": "exploratory_public_daily_rain_context",
        "calibration_ready": False,
        "n_events": len(rows),
        "n_events_with_station": len(matched),
        "n_events_without_station": len(rows) - len(matched),
        "n_dates_requested": len(dates_ok) + len(dates_failed),
        "n_dates_ok": len(dates_ok),
        "dates_failed": dates_failed,
        "daily_rain_mm_summary": {
            "min": min(rains) if rains else None,
            "median": sorted(rains)[len(rains) // 2] if rains else None,
            "max": max(rains) if rains else None,
            "events_ge_20mm": sum(1 for v in rains if v >= 20.0),
            "events_ge_50mm": sum(1 for v in rains if v >= 50.0),
        },
        "by_impact_level": by_impact_level,
        "top_events_by_nearest_daily_rain": [
            {
                "event_id": r["event_id"],
                "event_date": r["event_date"],
                "locality": r["locality"],
                "station_name": r["station_name"],
                "distance_km": r["distance_km"],
                "daily_rain_mm": r["daily_rain_mm"],
            }
            for r in top
        ],
        "sources": {
            "daily_precipitation": "https://www.meteorologia.gov.py/precipitacion-automatica/data.php?fecha=YYYY-MM-DD",
            "station_metadata": "https://meteorologia.gov.py/emas/data.json",
            "events": "datos/raudal/real_events.csv",
        },
        "caveat": (
            "DMH public historical values are daily accumulated precipitation "
            "per station, not 10-minute bursts and not verified raudal impact "
            "truth. Nearest-station matching uses approximate locality "
            "coordinates from media reports. This table is exploratory rain "
            "context only; it must not be used as a calibrated raudal label."
        ),
    }


def selftest() -> None:
    stations = {
        "A": {"code": "A", "name": "Luque", "department": "Central", "lat": -25.2358, "lon": -57.5147},
        "B": {"code": "B", "name": "Far", "department": "Itapúa", "lat": -27.33, "lon": -55.86},
    }
    events = [
        {"event_id": "e1", "event_date": "2026-12-18", "locality": "Luque", "impact_level": "high", "source": "test"},
        {"event_id": "e2", "event_date": "2026-12-19", "locality": "Asunción", "impact_level": "moderate", "source": "test"},
    ]
    daily = {
        "2026-12-18": [
            {"dmh_code": "A", "value": 45.2, "first_occurrence": "x", "last_occurrence": "y"},
            {"dmh_code": "B", "value": 2.0, "first_occurrence": "x", "last_occurrence": "y"},
        ],
        "2026-12-19": [],
    }
    rows = build_event_rows(events, daily, stations)
    assert rows[0]["status"] == "public_dmh_daily_station"
    assert rows[0]["station_code"] == "A"
    assert abs(float(rows[0]["daily_rain_mm"]) - 45.2) < 1e-6
    assert rows[1]["status"] == "no_station_data"
    report = build_report(rows, ["2026-12-18"], ["2026-12-19"])
    assert report["n_events_with_station"] == 1
    assert report["calibration_ready"] is False
    assert "not 10-minute" in report["caveat"]
    print("dmh rain history selftest: OK")


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch public DMH daily precipitation history")
    parser.add_argument("--refresh", action="store_true", help="ignore cached raw JSON")
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if args.selftest:
        selftest()
        return 0
    with EVENTS.open("r", encoding="utf-8", newline="") as handle:
        events = list(csv.DictReader(handle))
    stations = load_station_metadata(args.refresh)
    dates = sorted({event["event_date"] for event in events})
    daily_by_date: dict[str, list[dict]] = {}
    dates_ok: list[str] = []
    dates_failed: list[str] = []
    for index, date in enumerate(dates, start=1):
        try:
            payload = fetch_json(
                PRECIP_URL.format(date=date),
                CACHE_DIR / f"dmh_precip_{date}.json",
                args.refresh,
            )
            records = payload.get("data") if isinstance(payload, dict) else None
            if isinstance(records, list) and payload.get("status") == "success":
                daily_by_date[date] = records
                dates_ok.append(date)
            else:
                dates_failed.append(date)
        except RuntimeError as error:
            print(f"warning: {date}: {error}")
            dates_failed.append(date)
        if index % 10 == 0:
            print(f"  fetched {index}/{len(dates)} dates")
        time.sleep(0.12)
    rows = build_event_rows(events, daily_by_date, stations)
    OUT_CSV.parent.mkdir(parents=True, exist_ok=True)
    with OUT_CSV.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=CSV_FIELDS)
        writer.writeheader()
        writer.writerows(rows)
    report = build_report(rows, dates_ok, dates_failed)
    OUT_JSON.parent.mkdir(parents=True, exist_ok=True)
    OUT_JSON.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    WEB_JSON.parent.mkdir(parents=True, exist_ok=True)
    WEB_JSON.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"  ✓ {OUT_CSV.relative_to(ROOT)} ({len(rows)} events, {report['n_events_with_station']} with station)")
    print(f"  ✓ {OUT_JSON.relative_to(ROOT)} ({report['status']})")
    print(f"  ✓ {STATIONS_OUT.relative_to(ROOT)} ({len(stations)} stations)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
