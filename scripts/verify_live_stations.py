#!/usr/bin/env python3
"""Descriptive station verification for a live forecast snapshot.

Pairs a live MVP snapshot with public METAR/SPECI observations from the Iowa
Environmental Mesonet (IEM) ASOS archive and reports, for each station and
forecast lead:

    forecast hazard index at the station cell  vs  observed gust / rain

This closes a concrete gap: until now the live chain had no independent truth
at all. It does **not** claim forecast skill. The 0-100 fields are severity
indices, not calibrated probabilities, so this script deliberately emits no
POD, FAR, CSI or Brier score. Those require a calibrated probability and a
sample with enough positive events; the existing hindcast pipeline owns them.

Truth rules:
  * a station row is emitted only when a valid observation exists within
    ``--tolerance-min`` of the forecast valid time;
  * ``observed_event`` is 1 when the observed gust is >= ``--gust-kmh``,
    0 when a gust is reported below it, and the row is skipped when the gust
    is missing (``M``) or the station has no report;
  * demo/fallback snapshots fail closed with ``insufficient_data``;
  * observations are cached under ``datos/archive/surface`` so reruns are
    offline and reproducible.

Stations: 12 Paraguayan airports plus border airports in Argentina and Brazil.
They are used as independent meteorological truth, not as a national spatial
sample (see ``docs/VERIFICATION_DATASET.md``).

Usage:
    python3 scripts/verify_live_stations.py
    python3 scripts/verify_live_stations.py --snapshot datos/archive/snapshots/mvp_....json.gz
    python3 scripts/verify_live_stations.py --offline
    python3 scripts/verify_live_stations.py --observations /tmp/obs.csv
    python3 scripts/verify_live_stations.py --selftest

Outputs:
    datos/outputs/live_station_verification.csv
    datos/outputs/live_station_verification.json

Contract: ``ara-alert/live-station-verification/v1``.
"""

from __future__ import annotations

import argparse
import csv
import gzip
import hashlib
import http.client
import io
import json
import re
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Iterable

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/live-station-verification/v1"
SNAPSHOT_GLOB = ROOT / "datos" / "archive" / "snapshots"
CACHE_DIR = ROOT / "datos" / "archive" / "surface"
DEFAULT_CSV = ROOT / "datos" / "outputs" / "live_station_verification.csv"
DEFAULT_JSON = ROOT / "datos" / "outputs" / "live_station_verification.json"
ASOS_URL = "https://mesonet.agron.iastate.edu/cgi-bin/request/asos.py"
USER_AGENT = "ara-alert-live-verify/0.1 (+https://www.ara-alert.com)"
LIVE_MODES = {"live_gfs_gefs", "live_gfs_0p25", "live_ecmwf", "live_ecmwf_open"}

# ICAO -> (name, lat, lon). Paraguayan airports and border airports in
# Argentina/Brazil are included for pressure and verification coverage.
STATIONS: dict[str, tuple[str, float, float]] = {
    "SGAS": ("Asunción (PY)", -25.2397, -57.5192),
    "SGES": ("Ciudad del Este (PY)", -25.4541, -54.8436),
    "SGCO": ("Concepción (PY)", -23.4418, -57.4271),
    "SGEN": ("Encarnación (PY)", -27.3000, -55.9000),
    "SGGR": ("Saltos del Guairá (PY)", -24.0333, -54.3500),
    "SGLV": ("Puerto Casado (PY)", -22.2833, -57.9333),
    "SGME": ("Mariscal Estigarribia (PY)", -22.0167, -60.6000),
    "SGPC": ("Pozo Colorado (PY)", -23.5000, -58.7833),
    "SGPI": ("Pilar (PY)", -26.8815, -58.3180),
    "SGPJ": ("Pedro Juan Caballero (PY)", -22.6414, -55.8300),
    "SGSJ": ("San Juan Bautista (PY)", -26.6667, -57.1333),
    "SGSP": ("San Pedro (PY)", -24.0833, -57.0833),
    "SARP": ("Posadas (AR)", -27.3861, -55.9706),
    "SARC": ("Corrientes (AR)", -27.4455, -58.7619),
    "SARE": ("Resistencia (AR)", -27.4497, -59.0561),
    "SARF": ("Formosa (AR)", -26.2127, -58.2281),
    "SARI": ("Puerto Iguazú (AR)", -25.7373, -54.4734),
    "SBPP": ("Ponta Porã (BR)", -22.5500, -55.7000),
    "SBFI": ("Foz do Iguaçu (BR)", -25.5167, -54.5833),
    "SBCA": ("Cascavel (BR)", -25.0000, -53.5000),
}

CSV_FIELDS = [
    "snapshot",
    "cycle_utc",
    "data_mode",
    "station_id",
    "station_name",
    "station_lat",
    "station_lon",
    "valid_utc",
    "lead_hours",
    "lead_minutes",
    "forecast_wind_gust_index",
    "forecast_storm_index",
    "forecast_rain_index",
    "observed_gust_kt",
    "observed_gust_kmh",
    "gust_status",
    "observed_precip_mm",
    "observed_event",
    "obs_time_utc",
    "obs_delta_min",
    "truth_source",
]


# ---------------------------------------------------------------------------
# Small helpers
# ---------------------------------------------------------------------------


def utc_now() -> datetime:
    return datetime.now(timezone.utc)


def parse_utc(value: str | None) -> datetime | None:
    if not value:
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=timezone.utc)
    return parsed.astimezone(timezone.utc)


def iso_utc(value: datetime) -> str:
    return value.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def read_json(path: Path) -> dict:
    if path.suffix == ".gz":
        with gzip.open(path, "rt", encoding="utf-8") as handle:
            return json.load(handle)
    return json.loads(path.read_text(encoding="utf-8"))


def write_csv(path: Path, rows: Iterable[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=CSV_FIELDS, lineterminator="\n")
        writer.writeheader()
        for row in rows:
            writer.writerow(row)


# ---------------------------------------------------------------------------
# Snapshot handling
# ---------------------------------------------------------------------------


SNAPSHOT_TS = re.compile(r"mvp_(\d{8})_(\d{6})Z")


def issue_time_from_name(path: Path) -> datetime | None:
    match = SNAPSHOT_TS.search(path.name)
    if not match:
        return None
    try:
        return datetime.strptime(
            match.group(1) + match.group(2), "%Y%m%d%H%M%S"
        ).replace(tzinfo=timezone.utc)
    except ValueError:
        return None


def latest_live_snapshot(directory: Path) -> Path | None:
    candidates = sorted(
        path
        for path in directory.glob("mvp_*.json*")
        if path.suffix in {".json", ".gz"}
    )
    for path in reversed(candidates):
        try:
            payload = read_json(path)
        except (OSError, json.JSONDecodeError, EOFError):
            continue
        if payload.get("meta", {}).get("data_mode") in LIVE_MODES:
            return path
    return None


def select_recent_snapshots(
    directory: Path, lookback_hours: float = 24.0, now: datetime | None = None
) -> list[Path]:
    """Pick one archived live snapshot per NWP cycle in the lookback window.

    Repeated 10-minute snapshots share the same NWP cycle and would otherwise
    pseudo-replicate forecast rows. The earliest live snapshot per cycle is
    used so the full forecast horizon is available for later valid times.
    """
    now = now or utc_now()
    cutoff = now - timedelta(hours=lookback_hours)
    by_cycle: dict[str, tuple[datetime, Path]] = {}
    for path in sorted(directory.glob("mvp_*.json*")):
        if path.suffix not in {".json", ".gz"}:
            continue
        issued = issue_time_from_name(path)
        if issued is None or issued < cutoff or issued > now + timedelta(minutes=5):
            continue
        try:
            payload = read_json(path)
        except (OSError, json.JSONDecodeError, EOFError):
            continue
        meta = payload.get("meta", {})
        if meta.get("data_mode") not in LIVE_MODES:
            continue
        cycle = meta.get("generated_utc")
        if not isinstance(cycle, str) or not cycle:
            continue
        current = by_cycle.get(cycle)
        if current is None or issued < current[0]:
            by_cycle[cycle] = (issued, path)
    return [path for _, path in sorted(by_cycle.values(), key=lambda item: item[0])]


def grid_index(lon: float, lat: float, grid: dict) -> int | None:
    try:
        west, south, east, north = (float(v) for v in grid["bbox"])
        nx = int(grid["nx"])
        ny = int(grid["ny"])
    except (KeyError, TypeError, ValueError):
        return None
    if nx < 2 or ny < 2 or not (west <= lon <= east and south <= lat <= north):
        return None
    ix = round(((lon - west) / (east - west)) * (nx - 1))
    iy = round(((north - lat) / (north - south)) * (ny - 1))
    return max(0, min(ny - 1, iy)) * nx + max(0, min(nx - 1, ix))


def sample(frame: dict, field: str, index: int) -> int | None:
    values = frame.get(field)
    if not isinstance(values, list) or index >= len(values):
        return None
    value = values[index]
    if not isinstance(value, (int, float)):
        return None
    return int(round(value))


# ---------------------------------------------------------------------------
# ASOS truth
# ---------------------------------------------------------------------------


def asos_url(stations: list[str], start: datetime, end: datetime) -> str:
    params = {
        "station": list(stations),
        "data": ["sknt", "gust", "p01i"],
        "year1": start.year,
        "month1": start.month,
        "day1": start.day,
        "hour1": start.hour,
        "minute1": 0,
        "year2": end.year,
        "month2": end.month,
        "day2": end.day,
        "hour2": end.hour,
        "minute2": 0,
        "tz": "UTC",
        "format": "onlycomma",
        "latlon": "no",
        "missing": "M",
        "trace": "T",
        "direct": "no",
        "report_type": [3, 4],
    }
    return ASOS_URL + "?" + urllib.parse.urlencode(params, doseq=True)


def cache_paths(
    stations: list[str], start: datetime, end: datetime, cache_dir: Path
) -> tuple[Path, Path]:
    tag = f"{start.strftime('%Y%m%d%H')}_{end.strftime('%Y%m%d%H')}"
    digest = hashlib.sha1(",".join(sorted(stations)).encode()).hexdigest()[:8]
    base = cache_dir / f"asos_batch_v2_{tag}_{digest}"
    return base.with_suffix(".csv"), base.with_suffix(".meta.json")


def fetch_asos(
    stations: list[str],
    start: datetime,
    end: datetime,
    cache_dir: Path,
    offline: bool,
) -> tuple[str, str]:
    """Fetch all stations in one request. Returns (csv_text, provenance)."""
    cache_dir.mkdir(parents=True, exist_ok=True)
    csv_path, meta_path = cache_paths(stations, start, end, cache_dir)
    cached_text = csv_path.read_text(encoding="utf-8") if csv_path.exists() else None
    if csv_path.exists():
        meta = {}
        if meta_path.exists():
            try:
                meta = json.loads(meta_path.read_text(encoding="utf-8"))
            except json.JSONDecodeError:
                meta = {}
        fresh_cache = False
        if not offline:
            fetched = parse_utc(meta.get("fetched_utc"))
            fresh_cache = (
                fetched is not None
                and (utc_now() - fetched) <= timedelta(minutes=10)
            )
        if offline or fresh_cache:
            provenance = f"cache ({meta.get('source', 'IEM ASOS')})"
            return cached_text or "", provenance
    if offline:
        raise FileNotFoundError(f"no cached ASOS observations at {csv_path}")
    url = asos_url(stations, start, end)
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            text = response.read().decode("utf-8", "replace")
    except (OSError, urllib.error.URLError, http.client.HTTPException) as exc:
        if cached_text is not None:
            # A transient ASOS outage must not replace a valid archived
            # verification sample with an empty no_truth artifact.
            return cached_text, f"cache (stale fallback after network error: {exc})"
        raise
    csv_path.write_text(text, encoding="utf-8")
    meta_path.write_text(
        json.dumps(
            {
                "source": "Iowa Environmental Mesonet ASOS",
                "url": url,
                "fetched_utc": iso_utc(utc_now()),
                "stations": sorted(stations),
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    return text, "IEM ASOS"


def parse_asos(text: str) -> dict[str, list[dict]]:
    out: dict[str, list[dict]] = {}
    reader = csv.DictReader(io.StringIO(text))
    for raw in reader:
        station = (raw.get("station") or "").strip().upper()
        if not station:
            continue
        when = parse_utc((raw.get("valid") or "").strip().replace(" ", "T"))
        if when is None:
            continue
        gust_kt = _number(raw.get("gust"))
        precip_in = _number(raw.get("p01i"))
        sustained_kt = _number(raw.get("sknt"))
        out.setdefault(station, []).append(
            {
                "time": when,
                # An ASOS report with a sustained wind is a valid observation;
                # a null gust then means "no gust reported", i.e. no event.
                "valid": sustained_kt is not None,
                "gust_kt": gust_kt,
                "precip_mm": None if precip_in is None else round(precip_in * 25.4, 2),
            }
        )
    for rows in out.values():
        rows.sort(key=lambda row: row["time"])
    return out


def _number(value: str | None) -> float | None:
    if value is None:
        return None
    text = value.strip()
    if not text or text in {"M", "T", "S", "-"}:
        return 0.0 if text == "T" else None
    try:
        return float(text)
    except ValueError:
        return None


def nearest_observation(
    observations: list[dict], when: datetime, tolerance_min: int
) -> dict | None:
    best = None
    best_delta = None
    for row in observations:
        delta = abs((row["time"] - when).total_seconds()) / 60.0
        if delta <= tolerance_min and (best_delta is None or delta < best_delta):
            best, best_delta = row, delta
    if best is None:
        return None
    return {**best, "delta_min": round(best_delta or 0.0, 1)}


def observations_from_file(path: Path) -> dict[str, list[dict]]:
    """Load a truth CSV: station_id,valid_utc,gust_kt[,p01i]."""
    out: dict[str, list[dict]] = {}
    with path.open(encoding="utf-8", newline="") as handle:
        for row in csv.DictReader(handle):
            station = (row.get("station_id") or "").strip().upper()
            when = parse_utc((row.get("valid_utc") or "").strip())
            if not station or when is None:
                continue
            out.setdefault(station, []).append(
                {
                    "time": when,
                    "valid": True,
                    "gust_kt": _number(row.get("gust_kt")),
                    "precip_mm": _number(row.get("p01i")),
                }
            )
    for rows in out.values():
        rows.sort(key=lambda row: row["time"])
    return out


# ---------------------------------------------------------------------------
# Core
# ---------------------------------------------------------------------------


def temporal_contingency(
    rows: list[dict], index_threshold: int, event_kmh: float
) -> dict:
    """Descriptive contingency table on temporally matched station-lead rows."""
    counts = {
        "hits": 0,
        "misses": 0,
        "false_alarms": 0,
        "correct_negatives": 0,
    }
    for row in rows:
        forecast_index = row.get("forecast_wind_gust_index")
        observed = row.get("observed_event")
        if not isinstance(forecast_index, int) or observed not in (0, 1):
            continue
        predicted = forecast_index >= index_threshold
        if predicted and observed == 1:
            counts["hits"] += 1
        elif not predicted and observed == 1:
            counts["misses"] += 1
        elif predicted and observed == 0:
            counts["false_alarms"] += 1
        else:
            counts["correct_negatives"] += 1
    return {
        **counts,
        "sample_size": sum(counts.values()),
        "index_threshold": index_threshold,
        "observed_event_definition": f"observed gust >= {event_kmh:g} km/h",
        "join": (
            "forecast valid_utc matched to the nearest ASOS/METAR observation "
            "within tolerance_min"
        ),
        "descriptive_only": True,
        "skill_claim": False,
        "note": (
            "Descriptive counts on temporally matched station-lead rows using "
            "the 0-100 wind index threshold; not a calibrated probability or "
            "a seasonal skill claim."
        ),
    }


def build_report(
    snapshot_path: Path,
    stations: dict[str, tuple[str, float, float]],
    gust_kmh: float,
    tolerance_min: int,
    truth: dict[str, list[dict]],
    truth_sources: dict[str, str],
    generated_utc: str,
    index_threshold: int = 50,
) -> tuple[list[dict], dict]:
    payload = read_json(snapshot_path)
    meta = payload.get("meta", {})
    grid = meta.get("py_grid") or meta.get("grid") or {}
    frames = payload.get("py_frames") or payload.get("frames") or {}
    data_mode = str(meta.get("data_mode", "unknown"))
    cycle = parse_utc(meta.get("generated_utc"))
    hours = meta.get("forecast_hours") or []

    skipped: dict[str, int] = {}
    reasons: dict[str, list[str]] = {}

    def skip(reason: str, detail: str) -> None:
        skipped[reason] = skipped.get(reason, 0) + 1
        reasons.setdefault(reason, []).append(detail)

    summary = {
        "schema": SCHEMA,
        "generated_utc": generated_utc,
        "snapshot": str(snapshot_path.relative_to(ROOT))
        if snapshot_path.is_relative_to(ROOT)
        else str(snapshot_path),
        "data_mode": data_mode,
        "cycle_utc": iso_utc(cycle) if cycle else None,
        "threshold_kmh": gust_kmh,
        "tolerance_min": tolerance_min,
        "truth_source": "Iowa Environmental Mesonet ASOS (public)",
        "descriptive_only": True,
        "skill_claim": False,
        "calibration_note": (
            "The forecast fields are 0-100 hazard indices, not calibrated "
            "probabilities. No POD/FAR/CSI/Brier is emitted until the index is "
            "calibrated and the sample has enough positive events."
        ),
        "status": "descriptive",
        "n_rows": 0,
        "n_positive": 0,
        "n_negative": 0,
        "n_stations": 0,
        "observed_max_gust_kmh": None,
        "forecast_wind_gust_index_mean": None,
        "index_ge_50_count": 0,
        "skipped": skipped,
        "skipped_detail": reasons,
    }

    if data_mode not in LIVE_MODES:
        summary["status"] = "insufficient_data"
        summary["reason"] = f"snapshot is {data_mode}; station verification fails closed"
        return [], summary
    if cycle is None or not hours:
        summary["status"] = "insufficient_data"
        summary["reason"] = "snapshot has no cycle or forecast_hours"
        return [], summary

    rows: list[dict] = []
    for station_id, (name, lat, lon) in stations.items():
        index = grid_index(lon, lat, grid)
        if index is None:
            skip("outside_grid", f"{station_id} at {lat:.3f},{lon:.3f}")
            continue
        observations = truth.get(station_id, [])
        if not observations:
            skip("no_observation_file", station_id)
            continue
        for hour in hours:
            try:
                lead = int(hour)
            except (TypeError, ValueError):
                continue
            valid = cycle + timedelta(hours=lead)
            frame = frames.get(str(lead))
            if not isinstance(frame, dict):
                skip("missing_frame", f"{station_id} +{lead}h")
                continue
            obs = nearest_observation(observations, valid, tolerance_min)
            if obs is None:
                skip("no_observation_in_window", f"{station_id} +{lead}h {iso_utc(valid)}")
                continue
            if not obs.get("valid", False):
                skip("observation_invalid", f"{station_id} +{lead}h {iso_utc(valid)}")
                continue
            gust_kt = obs.get("gust_kt")
            observed_gust_kmh = (
                round(gust_kt * 1.852, 1) if gust_kt is not None else None
            )
            rows.append(
                {
                    "snapshot": summary["snapshot"],
                    "cycle_utc": summary["cycle_utc"],
                    "data_mode": data_mode,
                    "station_id": station_id,
                    "station_name": name,
                    "station_lat": lat,
                    "station_lon": lon,
                    "valid_utc": iso_utc(valid),
                    "lead_hours": lead,
                    "lead_minutes": lead * 60,
                    "forecast_wind_gust_index": sample(frame, "wind_gust", index),
                    "forecast_storm_index": sample(frame, "storm", index),
                    "forecast_rain_index": sample(frame, "rain", index),
                    "observed_gust_kt": round(gust_kt, 1) if gust_kt is not None else None,
                    "observed_gust_kmh": observed_gust_kmh,
                    "gust_status": "reported" if gust_kt is not None else "not_reported",
                    "observed_precip_mm": obs.get("precip_mm"),
                    "observed_event": 1
                    if observed_gust_kmh is not None
                    and observed_gust_kmh >= gust_kmh
                    else 0,
                    "obs_time_utc": iso_utc(obs["time"]),
                    "obs_delta_min": obs["delta_min"],
                    "truth_source": truth_sources.get(station_id, "IEM ASOS"),
                }
            )

    max_lead = max(int(h) for h in hours if str(h).isdigit()) if hours else 0
    window_end = cycle + timedelta(hours=max_lead)
    truth_window: dict[str, dict] = {}
    for station_id in stations:
        rows_in_window = [
            row
            for row in truth.get(station_id, [])
            if cycle <= row["time"] <= window_end and row.get("valid", True)
        ]
        gusts = [
            (row["gust_kt"], row["time"])
            for row in rows_in_window
            if row.get("gust_kt") is not None
        ]
        precip = sum(
            row["precip_mm"] for row in rows_in_window if row.get("precip_mm") is not None
        )
        peak = max(gusts, key=lambda item: item[0]) if gusts else None
        truth_window[station_id] = {
            "n_reports": len(rows_in_window),
            "n_gust_reports": len(gusts),
            "n_no_gust_reported": len(rows_in_window) - len(gusts),
            "max_gust_kmh": round(peak[0] * 1.852, 1) if peak else None,
            "max_gust_utc": iso_utc(peak[1]) if peak else None,
            "precip_mm": round(precip, 2),
        }
    summary["truth_window"] = truth_window
    gust_peaks = [
        item["max_gust_kmh"]
        for item in truth_window.values()
        if item["max_gust_kmh"] is not None
    ]
    summary["observed_max_gust_kmh"] = max(gust_peaks) if gust_peaks else None

    if not rows:
        summary["status"] = "no_truth"
        summary["reason"] = (
            "no station observation with a reported gust matched a forecast valid time"
        )
        summary["temporal_contingency"] = temporal_contingency(
            [], index_threshold, gust_kmh
        )
        return rows, summary

    indices = [
        row["forecast_wind_gust_index"]
        for row in rows
        if isinstance(row["forecast_wind_gust_index"], int)
    ]
    gusts = [
        row["observed_gust_kmh"]
        for row in rows
        if row["observed_gust_kmh"] is not None
    ]
    summary.update(
        {
            "n_rows": len(rows),
            "n_positive": sum(row["observed_event"] for row in rows),
            "n_negative": sum(1 for row in rows if row["observed_event"] == 0),
            "n_gust_reported": sum(1 for row in rows if row["gust_status"] == "reported"),
            "n_stations": len({row["station_id"] for row in rows}),
            "event_day": any(row["observed_event"] == 1 for row in rows),
            "observed_max_gust_kmh": max(gusts) if gusts else summary["observed_max_gust_kmh"],
            "forecast_wind_gust_index_mean": round(sum(indices) / len(indices), 1)
            if indices
            else None,
            "index_ge_50_count": sum(1 for value in indices if value >= 50),
            "temporal_contingency": temporal_contingency(
                rows, index_threshold, gust_kmh
            ),
        }
    )
    return rows, summary


def build_accumulated_report(
    snapshot_paths: list[Path],
    stations: dict[str, tuple[str, float, float]],
    gust_kmh: float,
    tolerance_min: int,
    truth: dict[str, list[dict]],
    truth_sources: dict[str, str],
    generated_utc: str,
    index_threshold: int = 50,
) -> tuple[list[dict], dict]:
    """Combine temporally matched rows from one snapshot per recent NWP cycle."""
    if len(snapshot_paths) == 1:
        return build_report(
            snapshot_paths[0],
            stations,
            gust_kmh,
            tolerance_min,
            truth,
            truth_sources,
            generated_utc,
            index_threshold,
        )

    all_rows: list[dict] = []
    summaries: list[dict] = []
    for path in snapshot_paths:
        rows, summary = build_report(
            path,
            stations,
            gust_kmh,
            tolerance_min,
            truth,
            truth_sources,
            generated_utc,
            index_threshold,
        )
        all_rows.extend(rows)
        summaries.append(summary)

    seen: set[tuple] = set()
    rows: list[dict] = []
    for row in sorted(
        all_rows,
        key=lambda r: (
            r["valid_utc"],
            r["station_id"],
            r["cycle_utc"],
            r["lead_hours"],
        ),
    ):
        key = (
            row["cycle_utc"],
            row["station_id"],
            row["valid_utc"],
            row["lead_hours"],
        )
        if key in seen:
            continue
        seen.add(key)
        rows.append(row)

    latest = summaries[-1] if summaries else {}
    cycles = sorted(
        {
            summary.get("cycle_utc")
            for summary in summaries
            if summary.get("cycle_utc")
        }
    )
    skipped: dict[str, int] = {}
    for summary in summaries:
        for key, value in (summary.get("skipped") or {}).items():
            skipped[key] = skipped.get(key, 0) + int(value)

    now = parse_utc(generated_utc) or utc_now()
    cycle_start = min(
        (parse_utc(c) for c in cycles if parse_utc(c)), default=now
    )
    truth_window: dict[str, dict] = {}
    for station_id in stations:
        rows_in_window = [
            row
            for row in truth.get(station_id, [])
            if cycle_start <= row["time"] <= now and row.get("valid", True)
        ]
        gusts = [
            (row["gust_kt"], row["time"])
            for row in rows_in_window
            if row.get("gust_kt") is not None
        ]
        precip = sum(
            row["precip_mm"]
            for row in rows_in_window
            if row.get("precip_mm") is not None
        )
        peak = max(gusts, key=lambda item: item[0]) if gusts else None
        truth_window[station_id] = {
            "n_reports": len(rows_in_window),
            "n_gust_reports": len(gusts),
            "n_no_gust_reported": len(rows_in_window) - len(gusts),
            "max_gust_kmh": round(peak[0] * 1.852, 1) if peak else None,
            "max_gust_utc": iso_utc(peak[1]) if peak else None,
            "precip_mm": round(precip, 2),
        }

    indices = [
        row["forecast_wind_gust_index"]
        for row in rows
        if isinstance(row.get("forecast_wind_gust_index"), int)
    ]
    gusts = [
        row["observed_gust_kmh"]
        for row in rows
        if row.get("observed_gust_kmh") is not None
    ]
    gust_peaks = [
        item["max_gust_kmh"]
        for item in truth_window.values()
        if item["max_gust_kmh"] is not None
    ]
    summary = {
        "schema": SCHEMA,
        "generated_utc": generated_utc,
        "snapshot": f"{len(snapshot_paths)} archived snapshots",
        "archived_snapshots": [path.name for path in snapshot_paths],
        "data_mode": latest.get("data_mode", "unknown"),
        "cycle_utc": latest.get("cycle_utc"),
        "cycles": cycles,
        "threshold_kmh": gust_kmh,
        "tolerance_min": tolerance_min,
        "truth_source": "Iowa Environmental Mesonet ASOS (public)",
        "descriptive_only": True,
        "skill_claim": False,
        "calibration_note": latest.get("calibration_note", ""),
        "status": "descriptive" if rows else "no_truth",
        "n_rows": len(rows),
        "n_positive": sum(row["observed_event"] for row in rows),
        "n_negative": sum(1 for row in rows if row["observed_event"] == 0),
        "n_gust_reported": sum(1 for row in rows if row["gust_status"] == "reported"),
        "n_stations": len({row["station_id"] for row in rows}),
        "event_day": any(row["observed_event"] == 1 for row in rows),
        "observed_max_gust_kmh": max(gusts) if gusts else (max(gust_peaks) if gust_peaks else None),
        "forecast_wind_gust_index_mean": round(sum(indices) / len(indices), 1)
        if indices
        else None,
        "index_ge_50_count": sum(1 for value in indices if value >= 50),
        "skipped": skipped,
        "truth_window": truth_window,
        "temporal_contingency": temporal_contingency(rows, index_threshold, gust_kmh),
    }
    if not rows:
        summary["reason"] = (
            "no station observation with a reported gust matched a forecast valid time"
        )
    return rows, summary


# ---------------------------------------------------------------------------
# Selftest
# ---------------------------------------------------------------------------


def _fixture_snapshot(directory: Path, data_mode: str = "live_gfs_gefs") -> Path:
    values = {
        "rain": [0, 0, 0, 0, 0, 0, 0, 0, 0],
        "storm": [0, 0, 0, 0, 0, 0, 0, 0, 0],
        "wind_gust": [0, 0, 0, 0, 80, 0, 0, 0, 0],
        "hail_proxy": [0] * 9,
        "flash_flood": [0] * 9,
    }
    snapshot = {
        "meta": {
            "data_mode": data_mode,
            "generated_utc": "2026-01-01T00:00:00Z",
            "forecast_hours": [0],
            "py_grid": {"bbox": [-60, -30, -50, -20], "nx": 3, "ny": 3},
        },
        "py_frames": {"0": values},
    }
    path = directory / f"mvp_fixture_{data_mode}.json"
    path.write_text(json.dumps(snapshot), encoding="utf-8")
    return path


def run_selftest() -> int:
    checks = 0
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        stations = {"SGFX": ("Fixture", -25.0, -55.0)}
        snapshot = _fixture_snapshot(root)
        truth = {"SGFX": [{"time": parse_utc("2026-01-01T00:20:00Z"), "valid": True, "gust_kt": 40.0, "precip_mm": 0.0}]}
        rows, summary = build_report(
            snapshot, stations, 70.0, 30, truth, {"SGFX": "selftest"}, iso_utc(utc_now())
        )
        assert len(rows) == 1, rows
        assert rows[0]["forecast_wind_gust_index"] == 80, rows[0]
        assert rows[0]["observed_event"] == 1, rows[0]
        assert rows[0]["obs_delta_min"] == 20.0, rows[0]
        # A reported gust below the threshold is a negative event, never a hit.
        truth_below = {
            "SGFX": [
                {
                    "time": parse_utc("2026-01-01T00:20:00Z"),
                    "valid": True,
                    "gust_kt": 30.0,
                    "precip_mm": 0.0,
                }
            ]
        }
        low_rows, low_summary = build_report(
            snapshot,
            stations,
            70.0,
            30,
            truth_below,
            {"SGFX": "selftest"},
            iso_utc(utc_now()),
        )
        assert low_rows[0]["observed_gust_kmh"] == 55.6, low_rows[0]
        assert low_rows[0]["observed_event"] == 0, low_rows[0]
        assert low_summary["temporal_contingency"]["false_alarms"] == 1, low_summary
        checks += 3
        assert summary["status"] == "descriptive", summary
        assert summary["n_positive"] == 1 and summary["n_negative"] == 0, summary
        contingency = summary["temporal_contingency"]
        assert contingency["hits"] == 1 and contingency["sample_size"] == 1, contingency
        assert contingency["descriptive_only"] is True, contingency
        checks += 8

        # A valid report with no gust is a true negative, not missing truth.
        truth_missing = {"SGFX": [{"time": parse_utc("2026-01-01T00:00:00Z"), "valid": True, "gust_kt": None, "precip_mm": 0.0}]}
        rows, summary = build_report(
            snapshot, stations, 70.0, 30, truth_missing, {"SGFX": "selftest"}, iso_utc(utc_now())
        )
        assert len(rows) == 1, rows
        assert rows[0]["gust_status"] == "not_reported", rows
        assert rows[0]["observed_event"] == 0, rows
        assert summary["n_negative"] == 1, summary
        checks += 4

        # Demo snapshots fail closed.
        demo = _fixture_snapshot(root, data_mode="demo_fallback")
        rows, summary = build_report(
            demo, stations, 70.0, 30, truth, {"SGFX": "selftest"}, iso_utc(utc_now())
        )
        assert rows == [], rows
        assert summary["status"] == "insufficient_data", summary
        checks += 2

        # Out-of-window observations are not used.
        truth_far = {"SGFX": [{"time": parse_utc("2026-01-01T03:00:00Z"), "valid": True, "gust_kt": 40.0, "precip_mm": 0.0}]}
        rows, summary = build_report(
            snapshot, stations, 70.0, 30, truth_far, {"SGFX": "selftest"}, iso_utc(utc_now())
        )
        assert rows == [], rows
        assert summary["skipped"].get("no_observation_in_window") == 1, summary
        checks += 2

        # Accumulated mode: one snapshot per recent NWP cycle, not every
        # 10-minute duplicate of the same cycle.
        base_payload = json.loads(snapshot.read_text(encoding="utf-8"))
        snap_a = root / "mvp_20260101_000500Z.json"
        snap_a.write_text(json.dumps(base_payload), encoding="utf-8")
        snap_dup = root / "mvp_20260101_002000Z.json"
        snap_dup.write_text(json.dumps(base_payload), encoding="utf-8")
        later = json.loads(json.dumps(base_payload))
        later["meta"]["generated_utc"] = "2026-01-01T06:00:00Z"
        snap_c = root / "mvp_20260101_060500Z.json"
        snap_c.write_text(json.dumps(later), encoding="utf-8")
        selected = select_recent_snapshots(
            root, lookback_hours=24, now=parse_utc("2026-01-01T07:00:00Z")
        )
        assert [p.name for p in selected] == [
            "mvp_20260101_000500Z.json",
            "mvp_20260101_060500Z.json",
        ], [p.name for p in selected]
        acc_rows, acc_summary = build_accumulated_report(
            selected,
            stations,
            70.0,
            30,
            truth,
            {"SGFX": "selftest"},
            iso_utc(utc_now()),
        )
        assert len(acc_rows) == 1, acc_rows
        assert acc_summary["n_rows"] == 1, acc_summary
        assert len(acc_summary["archived_snapshots"]) == 2, acc_summary
        assert acc_summary["temporal_contingency"]["hits"] == 1, acc_summary
        checks += 5

    print(f"selftest: OK ({checks} checks)")
    return 0


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--selftest", action="store_true")
    parser.add_argument("--snapshot", type=Path)
    parser.add_argument("--out-csv", type=Path, default=DEFAULT_CSV)
    parser.add_argument("--out-json", type=Path, default=DEFAULT_JSON)
    parser.add_argument("--observations", type=Path, help="truth CSV; bypasses ASOS fetch")
    parser.add_argument("--offline", action="store_true", help="use cached ASOS only")
    parser.add_argument("--stations", default=",".join(STATIONS))
    parser.add_argument("--gust-kmh", type=float, default=90.0, help="SAP W1 observed gust threshold (km/h)")
    parser.add_argument("--index-threshold", type=int, default=50)
    parser.add_argument("--tolerance-min", type=int, default=30)
    parser.add_argument("--lookback-hours", type=float, default=24.0)
    parser.add_argument(
        "--latest-only",
        action="store_true",
        help="use only the latest snapshot instead of accumulating recent archived cycles",
    )
    parser.add_argument("--cache-dir", type=Path, default=CACHE_DIR)
    return parser.parse_args(argv)


def run(args: argparse.Namespace) -> int:
    if args.snapshot:
        snapshots = [args.snapshot]
    elif args.latest_only:
        latest = latest_live_snapshot(SNAPSHOT_GLOB)
        snapshots = [latest] if latest else []
    else:
        snapshots = select_recent_snapshots(SNAPSHOT_GLOB, args.lookback_hours)
        if not snapshots:
            latest = latest_live_snapshot(SNAPSHOT_GLOB)
            snapshots = [latest] if latest else []
    if not snapshots:
        print("live verification: no live snapshot found", file=sys.stderr)
        return 1

    station_ids = [s.strip().upper() for s in args.stations.split(",") if s.strip()]
    stations = {sid: STATIONS[sid] for sid in station_ids if sid in STATIONS}
    if not stations:
        print("live verification: no known station in --stations", file=sys.stderr)
        return 2

    cycles = []
    for snapshot in snapshots:
        cycle_epoch = parse_utc(read_json(snapshot).get("meta", {}).get("generated_utc"))
        if cycle_epoch is not None:
            cycles.append(cycle_epoch)
    if cycles:
        start = min(cycles)
        end = max(max(cycles) + timedelta(hours=30), utc_now() + timedelta(hours=1))
    else:
        start = end = utc_now()

    truth: dict[str, list[dict]] = {}
    sources: dict[str, str] = {}
    if args.observations:
        truth = observations_from_file(args.observations)
        sources = {sid: f"file:{args.observations.name}" for sid in truth}
    else:
        try:
            text, provenance = fetch_asos(
                list(stations), start, end, args.cache_dir, args.offline
            )
            truth = parse_asos(text)
            sources = {sid: provenance for sid in truth}
        except (OSError, urllib.error.URLError) as exc:
            print(f"live verification: ASOS fetch failed: {exc}", file=sys.stderr)

    rows, summary = build_accumulated_report(
        snapshots,
        stations,
        args.gust_kmh,
        args.tolerance_min,
        truth,
        sources,
        iso_utc(utc_now()),
        args.index_threshold,
    )
    write_csv(args.out_csv, rows)
    args.out_json.parent.mkdir(parents=True, exist_ok=True)
    args.out_json.write_text(
        json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )

    print(
        f"live verification: {summary['status']} | {summary['n_rows']} rows "
        f"({summary['n_positive']} positive) | {summary['snapshot']}"
    )
    if summary.get("reason"):
        print(f"reason: {summary['reason']}")
    print(f"output: {args.out_csv}")
    print(f"output: {args.out_json}")
    return 0 if summary["status"] in {"descriptive", "no_truth"} else 1


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv if argv is not None else sys.argv[1:])
    if args.selftest:
        return run_selftest()
    return run(args)


if __name__ == "__main__":
    raise SystemExit(main())
