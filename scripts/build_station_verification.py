#!/usr/bin/env python3
"""Pair archived live forecasts with nearest station observations.

This is the ingestion/matching half of the continuous station verification
pipeline. It reads the shadow archive (gzipped MVP snapshots) and archived
surface observations from DMH EMAs, OMBG-UNA and METAR/SPECI, samples each
forecast grid at every station location, matches the forecast valid time to
the closest observation within ``--tolerance-min``, and writes one auditable
row per forecast-cycle x lead x station.

Scoring stays in R (``scripts/score_station_verification.R``). This connector
never invents truth:

* a station/forecast pair is emitted only when an archived observation exists
  within the tolerance;
* ``demo_fallback`` snapshots are excluded;
* repeated 10-minute snapshots of the same NWP cycle are deduplicated (earliest
  snapshot per cycle is used so future leads remain available);
* OMBG rainfall is reconstructed from the cumulative ``dailyrainin`` series;
  DMH ``precipitacion`` is treated as the documented 10-minute accumulation;
* METAR/SPECI provides wind, gust, QNH and present-weather evidence, not rain
  amounts.

Usage:
  python3 scripts/build_station_verification.py \
    --snapshots-dir datos/archive/snapshots \
    --surface-dir datos/archive/surface \
    --out-csv datos/outputs/station_verification_pairs.csv \
    --meta-out datos/outputs/station_verification_pairs_meta.json
  python3 scripts/build_station_verification.py --selftest

Contract: ``ara-alert/station-verification-pairs/v1``.
"""

from __future__ import annotations

import argparse
import bisect
import csv
import gzip
import json
import math
import re
import shutil
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/station-verification-pairs/v1"
LIVE_MODES = {"live_gfs_gefs", "live_gfs_0p25", "live_ecmwf", "live_ecmwf_open"}

try:
    from verify_live_stations import STATIONS as METAR_STATIONS
except Exception:  # pragma: no cover - script copied alone
    METAR_STATIONS = {
        "SGAS": ("Asunción (PY)", -25.2397, -57.5192),
        "SGES": ("Ciudad del Este (PY)", -25.4541, -54.8436),
        "SGCO": ("Concepción (PY)", -23.4418, -57.4271),
        "SGEN": ("Encarnación (PY)", -27.3000, -55.9000),
        "SGGR": ("Saltos del Guairá (PY)", -24.0333, -54.3500),
        "SGLV": ("Puerto Casado (PY)", -22.2833, -57.9333),
        "SGME": ("Mariscal Estigarribia (PY)", -22.0167, -60.6000),
        "SGPC": ("Pozo Colorado (PY)", -23.5000, -58.7833),
        "SGPI": ("Pilar (PY)", -26.8815, -58.3180),
        "SGPJ": ("Pedro Juan Caballero (PY)", -22.6415, -55.8300),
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

INHG_TO_HPA = 33.8638866667
MPH_TO_KMH = 1.609344
MPS_TO_KMH = 3.6
INCH_TO_MM = 25.4

STATION_CSV_FIELDS = [
    "cycle_utc",
    "snapshot",
    "data_mode",
    "hazard_model_version",
    "valid_utc",
    "lead_hours",
    "station_id",
    "station_name",
    "source",
    "station_lat",
    "station_lon",
    "grid_cell_lat",
    "grid_cell_lon",
    "grid_distance_km",
    "forecast_rain",
    "forecast_rain_mmh",
    "forecast_rain_torrential",
    "forecast_storm",
    "forecast_wind_gust",
    "forecast_hail_proxy",
    "forecast_flash_flood",
    "obs_time_utc",
    "obs_delta_min",
    "obs_rain_10min_mm",
    "obs_rain_mmh",
    "obs_wind_kmh",
    "obs_gust_kmh",
    "obs_qnh_hpa",
    "obs_temp_c",
    "obs_wx",
    "obs_rain_heavy",
    "obs_rain_torrential",
    "obs_storm",
    "obs_gust70",
    "obs_gust90",
]

_ISO_TZ = re.compile(r"([+-]\d{2})(\d{2})$")


def parse_utc(value: str | None) -> datetime | None:
    if not value:
        return None
    text = str(value).strip().replace("Z", "+00:00")
    text = _ISO_TZ.sub(r"\1:\2", text)
    try:
        parsed = datetime.fromisoformat(text)
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=timezone.utc)
    return parsed.astimezone(timezone.utc)


def iso_utc(value: datetime | None) -> str:
    if value is None:
        return ""
    return value.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def round_or_blank(value: float | None, digits: int = 2) -> Any:
    if value is None or not math.isfinite(value):
        return ""
    return round(value, digits)


def flag_or_blank(condition: bool | None) -> Any:
    if condition is None:
        return ""
    return 1 if condition else 0


def num(value: Any) -> float | None:
    if isinstance(value, bool) or value is None:
        return None
    try:
        out = float(value)
    except (TypeError, ValueError):
        return None
    return out if math.isfinite(out) else None


def file_stamp(path: Path) -> datetime | None:
    m = re.search(r"_(\d{8})_(\d{6})Z", path.name)
    if not m:
        return None
    try:
        return datetime.strptime(m.group(1) + m.group(2), "%Y%m%d%H%M%S").replace(
            tzinfo=timezone.utc
        )
    except ValueError:
        return None


def snapshot_issue_time(path: Path) -> datetime | None:
    m = re.search(r"mvp_(\d{8})_(\d{6})Z", path.name)
    if not m:
        return None
    try:
        return datetime.strptime(m.group(1) + m.group(2), "%Y%m%d%H%M%S").replace(
            tzinfo=timezone.utc
        )
    except ValueError:
        return None


def read_json(path: Path) -> Any:
    if path.suffix == ".gz" or path.name.endswith(".json.gz"):
        with gzip.open(path, "rt", encoding="utf-8") as handle:
            return json.load(handle)
    return json.loads(path.read_text(encoding="utf-8"))


class StationBook:
    def __init__(self) -> None:
        self.stations: dict[str, dict[str, Any]] = {}

    def station(
        self,
        station_id: str,
        name: str,
        source: str,
        lat: float,
        lon: float,
    ) -> dict[str, Any]:
        item = self.stations.get(station_id)
        if item is None:
            item = {
                "id": station_id,
                "name": name,
                "source": source,
                "lat": lat,
                "lon": lon,
                "obs": {},
            }
            self.stations[station_id] = item
        else:
            if not item.get("name") or item.get("name") == station_id:
                item["name"] = name
            item["lat"] = lat
            item["lon"] = lon
        return item

    def add_obs(self, station: dict[str, Any], epoch: int, obs: dict[str, Any]) -> None:
        # Same observation seen in overlapping archive snapshots is replaced,
        # never counted twice.
        current = station["obs"].get(epoch)
        if current is None:
            station["obs"][epoch] = obs
        else:
            for key, value in obs.items():
                if value is not None:
                    current[key] = value

    def finalize(self) -> list[dict[str, Any]]:
        out = []
        for station in self.stations.values():
            if not station["obs"]:
                continue
            epochs = sorted(station["obs"])
            station["epochs"] = epochs
            station["series"] = [station["obs"][e] for e in epochs]
            del station["obs"]
            out.append(station)
        return out


def recent_surface_files(directory: Path, prefix: str, cutoff_epoch: float) -> list[Path]:
    files = []
    for path in sorted(directory.glob(f"{prefix}_*")):
        stamp = file_stamp(path)
        if stamp is None:
            continue
        if stamp.timestamp() + 2 * 3600 < cutoff_epoch:
            continue
        files.append(path)
    return files


def load_dmh_emas(directory: Path, book: StationBook, cutoff_epoch: float) -> int:
    loaded = 0
    for path in recent_surface_files(directory, "dmh_emas", cutoff_epoch):
        try:
            root = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            continue
        est = root.get("estaciones") or {}
        if not isinstance(est, dict):
            continue
        for code, item in est.items():
            meta = item.get("metadatos") or {}
            obs = item.get("ultima_observacion") or {}
            lat = num(meta.get("latitud"))
            lon = num(meta.get("longitud"))
            if lat is None or lon is None:
                continue
            obs_time = parse_utc((obs.get("fecha") or {}).get("utc"))
            if obs_time is None:
                continue
            if obs_time.timestamp() < cutoff_epoch - 3 * 3600:
                continue
            precip = num((obs.get("precipitacion") or {}).get("valor"))
            wind_ms = num((obs.get("velocidad_viento") or {}).get("valor"))
            qnh = num((obs.get("presion_qnh") or {}).get("valor"))
            temp = num((obs.get("temperatura_aire") or {}).get("valor"))
            station = book.station(
                code,
                str(meta.get("nombre") or code),
                "DMH_EMA",
                lat,
                lon,
            )
            rain_mmh = precip * 6.0 if precip is not None else None
            book.add_obs(
                station,
                int(round(obs_time.timestamp())),
                {
                    "source": "DMH_EMA",
                    "rain_10min_mm": precip,
                    "rain_mmh": rain_mmh,
                    "wind_kmh": wind_ms * MPS_TO_KMH if wind_ms is not None else None,
                    "gust_kmh": None,
                    "qnh_hpa": qnh,
                    "temp_c": temp,
                    "wx": None,
                },
            )
            loaded += 1
    return loaded


def load_ombg(directory: Path, book: StationBook, cutoff_epoch: float) -> int:
    rows: dict[int, dict[str, float | str | None]] = {}
    for path in recent_surface_files(directory, "ombg", cutoff_epoch):
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            continue
        if not isinstance(data, list):
            continue
        for row in data:
            raw = num(row.get("dateutc"))
            if raw is None or raw <= 0:
                continue
            secs = raw / 1000.0 if raw > 1e11 else raw
            epoch = int(round(secs))
            if epoch < cutoff_epoch - 3 * 3600:
                continue
            rows[epoch] = {
                "daily_in": num(row.get("dailyrainin")),
                "wind_mph": num(row.get("windspeedmph")),
                "gust_mph": num(row.get("windgustmph")),
                "dir": num(row.get("winddir")),
                "pressure_inhg": num(row.get("baromrelin")),
                "temp_f": num(row.get("tempf")),
                "rh": num(row.get("humidity")),
                "date": row.get("date") if isinstance(row.get("date"), str) else None,
            }
    if not rows:
        return 0
    epochs = sorted(rows)
    station = book.station(
        "OMBG",
        "Observatorio San Lorenzo (UNA)",
        "OMBG_UNA",
        -25.335,
        -57.516,
    )

    def rain_increment(prev: dict[str, Any], cur: dict[str, Any]) -> float:
        a = prev.get("daily_in")
        b = cur.get("daily_in")
        if a is None or b is None:
            return 0.0
        return (b - a) if b >= a else max(0.0, b)

    loaded = 0
    for j, epoch in enumerate(epochs):
        row = rows[epoch]
        baseline_idx = bisect.bisect_right(epochs, epoch - 600, 0, j + 1) - 1
        rain_10 = None
        if baseline_idx >= 0 and epoch - epochs[baseline_idx] <= 1200:
            total_in = 0.0
            counted = False
            for k in range(baseline_idx + 1, j + 1):
                prev = rows[epochs[k - 1]]
                cur = rows[epochs[k]]
                if prev.get("daily_in") is not None and cur.get("daily_in") is not None:
                    total_in += rain_increment(prev, cur)
                    counted = True
            if counted:
                rain_10 = total_in * INCH_TO_MM
        elif baseline_idx < 0 and epochs[0] >= epoch - 600:
            total_in = 0.0
            counted = False
            for k in range(1, j + 1):
                prev = rows[epochs[k - 1]]
                cur = rows[epochs[k]]
                if prev.get("daily_in") is not None and cur.get("daily_in") is not None:
                    total_in += rain_increment(prev, cur)
                    counted = True
            if counted:
                rain_10 = total_in * INCH_TO_MM
        wind_mph = row.get("wind_mph")
        gust_mph = row.get("gust_mph")
        pressure = row.get("pressure_inhg")
        temp_f = row.get("temp_f")
        book.add_obs(
            station,
            epoch,
            {
                "source": "OMBG_UNA",
                "rain_10min_mm": rain_10,
                "rain_mmh": rain_10 * 6.0 if rain_10 is not None else None,
                "wind_kmh": wind_mph * MPH_TO_KMH if wind_mph is not None else None,
                "gust_kmh": gust_mph * MPH_TO_KMH if gust_mph is not None else None,
                "qnh_hpa": pressure * INHG_TO_HPA if pressure is not None else None,
                "temp_c": (temp_f - 32.0) * 5.0 / 9.0 if temp_f is not None else None,
                "wx": None,
                "wind_dir_deg": row.get("dir"),
            },
        )
        loaded += 1
    return loaded


def parse_metar_epoch(token: str, ref: datetime) -> datetime | None:
    m = re.match(r"^(\d{2})(\d{2})(\d{2})Z$", token)
    if not m:
        return None
    day, hour, minute = (int(x) for x in m.groups())
    if not (1 <= day <= 31 and hour <= 23 and minute <= 59):
        return None
    candidates = []
    for shift in (-1, 0, 1):
        month_index = ref.year * 12 + (ref.month - 1) + shift
        year, month0 = divmod(month_index, 12)
        month = month0 + 1
        try:
            dt = datetime(year, month, day, hour, minute, tzinfo=timezone.utc)
        except ValueError:
            continue
        candidates.append(dt)
    if not candidates:
        return None
    return min(candidates, key=lambda dt: abs((dt - ref).total_seconds()))


WIND_RE = re.compile(r"^(\d{3}|VRB)(\d{2,3})(?:G(\d{2,3}))?KT$")
QNH_RE = re.compile(r"Q(\d{4})")
TEMP_RE = re.compile(r"^(-?\d{1,2}|M\d{1,2})/(M?\d{1,2})?$")


def parse_metar_line(
    line: str,
    station_id: str,
    ref_time: datetime,
) -> tuple[int, dict[str, Any]] | None:
    tokens = line.split()
    if len(tokens) < 4 or tokens[0] not in {"METAR", "SPECI"} or tokens[1] != station_id:
        return None
    obs_time = None
    wind_kt = None
    gust_kt = None
    qnh = None
    temp_c = None
    wx_parts: list[str] = []
    for tok in tokens[2:]:
        if re.fullmatch(r"\d{6}Z", tok):
            obs_time = parse_metar_epoch(tok, ref_time)
            continue
        wm = WIND_RE.match(tok)
        if wm:
            wind_kt = float(wm.group(2))
            if wm.group(3):
                gust_kt = float(wm.group(3))
            continue
        qm = QNH_RE.search(tok)
        if qm:
            qnh = float(qm.group(1))
        tm = TEMP_RE.match(tok)
        if tm:
            value = tm.group(1).replace("M", "-")
            try:
                temp_c = float(value)
            except ValueError:
                pass
        if tok.startswith("RE"):
            continue
        if any(key in tok for key in ("TS", "RA", "SH", "DZ", "GR")):
            wx_parts.append(tok)
    if obs_time is None:
        return None
    wx = " ".join(wx_parts) if wx_parts else ""
    return int(round(obs_time.timestamp())), {
        "source": "METAR",
        "rain_10min_mm": None,
        "rain_mmh": None,
        "wind_kmh": wind_kt * 1.852 if wind_kt is not None else None,
        "gust_kmh": gust_kt * 1.852 if gust_kt is not None else None,
        "qnh_hpa": qnh,
        "temp_c": temp_c,
        "wx": wx,
    }


def load_metar(directory: Path, book: StationBook, cutoff_epoch: float) -> int:
    loaded = 0
    for path in recent_surface_files(directory, "metar", cutoff_epoch):
        stamp = file_stamp(path)
        if stamp is None:
            continue
        try:
            lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
        except Exception:
            continue
        for line in lines:
            tokens = line.split()
            if len(tokens) < 4 or tokens[0] not in {"METAR", "SPECI"}:
                continue
            icao = tokens[1]
            if icao not in METAR_STATIONS:
                continue
            parsed = parse_metar_line(line, icao, stamp)
            if parsed is None:
                continue
            epoch, obs = parsed
            if epoch < cutoff_epoch - 3 * 3600:
                continue
            name, lat, lon = METAR_STATIONS[icao]
            station = book.station(icao, name, "METAR", lat, lon)
            book.add_obs(station, epoch, obs)
            loaded += 1
    return loaded


def grid_index(lon: float, lat: float, grid: dict[str, Any]) -> tuple[int, float, float] | None:
    try:
        west, south, east, north = (float(v) for v in grid["bbox"])
        nx = int(grid["nx"])
        ny = int(grid["ny"])
    except (KeyError, TypeError, ValueError):
        return None
    if nx < 2 or ny < 2 or not (west <= lon <= east and south <= lat <= north):
        return None
    ix = int(round(((lon - west) / (east - west)) * (nx - 1)))
    iy = int(round(((north - lat) / (north - south)) * (ny - 1)))
    ix = max(0, min(nx - 1, ix))
    iy = max(0, min(ny - 1, iy))
    dlon = (east - west) / (nx - 1)
    dlat = (north - south) / (ny - 1)
    cell_lon = west + ix * dlon
    cell_lat = north - iy * dlat
    return iy * nx + ix, cell_lat, cell_lon


def distance_km(lat1: float, lon1: float, lat2: float, lon2: float) -> float:
    mean_lat = math.radians((lat1 + lat2) / 2.0)
    dx = (lon1 - lon2) * 101.0 * math.cos(mean_lat)
    dy = (lat1 - lat2) * 110.57
    return math.hypot(dx, dy)


def nearest_observation(
    station: dict[str, Any], valid_epoch: int, tolerance_sec: int
) -> tuple[int, dict[str, Any]] | None:
    epochs = station["epochs"]
    if not epochs:
        return None
    pos = bisect.bisect_left(epochs, valid_epoch)
    candidates = []
    for idx in (pos - 1, pos):
        if 0 <= idx < len(epochs):
            delta = abs(epochs[idx] - valid_epoch)
            if delta <= tolerance_sec:
                # Prefer the closest time; on a tie prefer the observation at
                # or before the valid time (no future leak when avoidable).
                future = 0 if epochs[idx] <= valid_epoch else 1
                candidates.append((delta, future, epochs[idx], station["series"][idx]))
    if not candidates:
        return None
    delta, _, epoch, obs = min(candidates, key=lambda x: (x[0], x[1]))
    return epoch, obs


def peek_snapshot_header(path: Path) -> tuple[str, str, str] | None:
    """Read just the JSON prefix so duplicate cycles/non-live files skip the
    expensive 27k-cell grid arrays. `meta` is serialized near the start of the
    MVP snapshot contract; fall back to full parse if the prefix is unclear.
    The third value is the hazard model version ("" for legacy snapshots)."""
    try:
        if path.suffix == ".gz" or path.name.endswith(".json.gz"):
            with gzip.open(path, "rt", encoding="utf-8", errors="ignore") as handle:
                head = handle.read(16384)
        else:
            with path.open("r", encoding="utf-8", errors="ignore") as handle:
                head = handle.read(16384)
    except Exception:
        return None
    mode_m = re.search(r'"data_mode"\s*:\s*"([^"]+)"', head)
    cycle_m = re.search(r'"generated_utc"\s*:\s*"([^"]+)"', head)
    if not mode_m or not cycle_m:
        return None
    version_m = re.search(r'"hazard_model_version"\s*:\s*"([^"]*)"', head)
    return mode_m.group(1), cycle_m.group(1), version_m.group(1) if version_m else ""


def parse_snapshot_payload(payload: dict[str, Any]) -> dict[str, Any] | None:
    meta = payload.get("meta") or {}
    if meta.get("data_mode") not in LIVE_MODES:
        return None
    cycle = parse_utc(meta.get("generated_utc"))
    grid = meta.get("py_grid")
    frames = payload.get("py_frames")
    if cycle is None or not isinstance(grid, dict) or not isinstance(frames, dict):
        return None
    hours = meta.get("forecast_hours")
    if not isinstance(hours, list) or not hours:
        hours = sorted(int(h) for h in frames if str(h).isdigit())
    return {"meta": meta, "cycle": cycle, "grid": grid, "frames": frames, "hours": hours}


def snapshot_candidates(snapshots_dir: Path, lookback_hours: float, now: datetime) -> list[Path]:
    cutoff = now - timedelta(hours=lookback_hours)
    out = []
    for path in sorted(snapshots_dir.glob("mvp_*.json*")):
        if path.suffix not in {".json", ".gz"} and not path.name.endswith(".json.gz"):
            continue
        issued = snapshot_issue_time(path)
        if issued is None or issued < cutoff or issued > now + timedelta(minutes=10):
            continue
        out.append(path)
    return out


def build_pairs(
    snapshots_dir: Path,
    surface_dir: Path,
    *,
    lookback_hours: float = 48.0,
    tolerance_min: float = 15.0,
    now: datetime | None = None,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    now = now or datetime.now(timezone.utc)
    cutoff = now - timedelta(hours=lookback_hours)
    cutoff_epoch = cutoff.timestamp()
    book = StationBook()
    counts = {
        "dmh_observations": load_dmh_emas(surface_dir, book, cutoff_epoch),
        "ombg_observations": load_ombg(surface_dir, book, cutoff_epoch),
        "metar_observations": load_metar(surface_dir, book, cutoff_epoch),
    }
    stations = book.finalize()
    tolerance_sec = int(round(tolerance_min * 60))
    rows: list[dict[str, Any]] = []
    # cycle_utc -> hazard_model_version of the snapshot kept for that cycle.
    seen_cycles: dict[str, str] = {}
    audit = {
        "schema": SCHEMA,
        "generated_utc": iso_utc(now),
        "lookback_hours": lookback_hours,
        "tolerance_min": tolerance_min,
        "snapshots_scanned": 0,
        "snapshots_used": 0,
        "snapshots_skipped_duplicate_cycle": 0,
        "snapshots_upgraded_versioned_cycle": 0,
        "snapshots_skipped_non_live": 0,
        "snapshots_unreadable": 0,
        "observation_files_loaded": counts,
        "stations_with_observations": len(stations),
        "stations_by_source": {},
        "hazard_model_versions": {},
        "n_pairs": 0,
        "n_cycles": 0,
        "first_valid_utc": "",
        "last_valid_utc": "",
    }
    for st in stations:
        src = st["source"]
        audit["stations_by_source"][src] = audit["stations_by_source"].get(src, 0) + 1

    candidates = snapshot_candidates(snapshots_dir, lookback_hours, now)
    audit["snapshots_scanned"] = len(candidates)
    for path in candidates:
        header = peek_snapshot_header(path)
        header_version = ""
        if header is not None:
            header_mode, header_cycle, header_version = header
            if header_mode not in LIVE_MODES:
                audit["snapshots_skipped_non_live"] += 1
                continue
            header_cycle_dt = parse_utc(header_cycle)
            if header_cycle_dt is not None:
                cycle_key = iso_utc(header_cycle_dt)
                if cycle_key in seen_cycles and not (
                    not seen_cycles[cycle_key] and header_version
                ):
                    # Same cycle already kept. A legacy snapshot is replaced
                    # only by the first versioned snapshot of the same cycle
                    # (the model output is unchanged; the version identifies
                    # the hazard pipeline). Otherwise keep the earliest.
                    audit["snapshots_skipped_duplicate_cycle"] += 1
                    continue
        try:
            payload = read_json(path)
        except Exception:
            audit["snapshots_unreadable"] += 1
            continue
        meta = payload.get("meta") or {}
        if meta.get("data_mode") not in LIVE_MODES:
            audit["snapshots_skipped_non_live"] += 1
            continue
        parsed = parse_snapshot_payload(payload)
        if parsed is None:
            audit["snapshots_unreadable"] += 1
            continue
        cycle_key = iso_utc(parsed["cycle"])
        model_version = str(meta.get("hazard_model_version") or "").strip()
        versions = audit["hazard_model_versions"]
        if cycle_key in seen_cycles:
            previous_version = seen_cycles[cycle_key]
            if not previous_version and model_version:
                # Replace the legacy snapshot rows with this versioned one.
                rows = [r for r in rows if r["cycle_utc"] != cycle_key]
                audit["snapshots_upgraded_versioned_cycle"] += 1
                audit["snapshots_used"] = max(0, audit["snapshots_used"] - 1)
                prev_key = previous_version or "legacy"
                if versions.get(prev_key, 0) > 0:
                    versions[prev_key] -= 1
            else:
                # Prefix may have differed (e.g. malformed/older snapshot
                # layout); keep the one-cycle dedupe exact after parsing.
                audit["snapshots_skipped_duplicate_cycle"] += 1
                continue
        seen_cycles[cycle_key] = model_version
        audit["snapshots_used"] += 1
        version_key = model_version or "legacy"
        versions[version_key] = versions.get(version_key, 0) + 1
        cycle = parsed["cycle"]
        grid = parsed["grid"]
        frames = parsed["frames"]
        station_cells: dict[str, tuple[int, float, float, float]] = {}
        for st in stations:
            gi = grid_index(st["lon"], st["lat"], grid)
            if gi is None:
                continue
            idx, cell_lat, cell_lon = gi
            station_cells[st["id"]] = (
                idx,
                cell_lat,
                cell_lon,
                distance_km(st["lat"], st["lon"], cell_lat, cell_lon),
            )
        if not station_cells:
            continue
        for raw_h in parsed["hours"]:
            try:
                h = int(raw_h)
            except (TypeError, ValueError):
                continue
            if h < 0:
                continue
            frame = frames.get(str(h))
            if not isinstance(frame, dict):
                continue
            valid = cycle + timedelta(hours=h)
            valid_epoch = int(round(valid.timestamp()))
            if valid > now + timedelta(minutes=10):
                continue
            fields = {}
            for field in (
                "rain",
                "rain_mmh",
                "rain_torrential",
                "storm",
                "wind_gust",
                "hail_proxy",
                "flash_flood",
            ):
                arr = frame.get(field)
                fields[field] = arr if isinstance(arr, list) else None
            for st in stations:
                cell = station_cells.get(st["id"])
                if cell is None:
                    continue
                idx, cell_lat, cell_lon, cell_dist = cell
                forecast = {}
                any_forecast = False
                for field, arr in fields.items():
                    value = arr[idx] if arr is not None and idx < len(arr) else None
                    if isinstance(value, (int, float)):
                        forecast[field] = value
                        any_forecast = True
                    else:
                        forecast[field] = None
                if not any_forecast:
                    continue
                match = nearest_observation(st, valid_epoch, tolerance_sec)
                if match is None:
                    continue
                obs_epoch, obs = match
                rain10 = obs.get("rain_10min_mm")
                rain_mmh = obs.get("rain_mmh")
                gust = obs.get("gust_kmh")
                wind = obs.get("wind_kmh")
                wx = obs.get("wx")
                flux = []
                if rain_mmh is not None:
                    flux.append(rain_mmh >= 15.0)
                if gust is not None:
                    flux.append(gust >= 70.0)
                elif wind is not None and obs.get("source") == "DMH_EMA" and wind >= 60.0:
                    flux.append(True)
                if wx is not None:
                    flux.append("TS" in wx)
                observed_storm = flag_or_blank(any(flux)) if flux else ""
                row = {
                    "cycle_utc": iso_utc(cycle),
                    "snapshot": path.name,
                    "data_mode": meta.get("data_mode", ""),
                    "hazard_model_version": model_version,
                    "valid_utc": iso_utc(valid),
                    "lead_hours": h,
                    "station_id": st["id"],
                    "station_name": st["name"],
                    "source": st["source"],
                    "station_lat": round(st["lat"], 4),
                    "station_lon": round(st["lon"], 4),
                    "grid_cell_lat": round(cell_lat, 4),
                    "grid_cell_lon": round(cell_lon, 4),
                    "grid_distance_km": round(cell_dist, 2),
                    "forecast_rain": forecast["rain"] if forecast["rain"] is not None else "",
                    "forecast_rain_mmh": round_or_blank(forecast["rain_mmh"], 2),
                    "forecast_rain_torrential": forecast["rain_torrential"]
                    if forecast["rain_torrential"] is not None
                    else "",
                    "forecast_storm": forecast["storm"] if forecast["storm"] is not None else "",
                    "forecast_wind_gust": forecast["wind_gust"]
                    if forecast["wind_gust"] is not None
                    else "",
                    "forecast_hail_proxy": forecast["hail_proxy"]
                    if forecast["hail_proxy"] is not None
                    else "",
                    "forecast_flash_flood": forecast["flash_flood"]
                    if forecast["flash_flood"] is not None
                    else "",
                    "obs_time_utc": iso_utc(datetime.fromtimestamp(obs_epoch, tz=timezone.utc)),
                    "obs_delta_min": round((obs_epoch - valid_epoch) / 60.0, 1),
                    "obs_rain_10min_mm": round_or_blank(rain10, 2),
                    "obs_rain_mmh": round_or_blank(rain_mmh, 2),
                    "obs_wind_kmh": round_or_blank(wind, 1),
                    "obs_gust_kmh": round_or_blank(gust, 1),
                    "obs_qnh_hpa": round_or_blank(obs.get("qnh_hpa"), 1),
                    "obs_temp_c": round_or_blank(obs.get("temp_c"), 1),
                    "obs_wx": wx or "",
                    "obs_rain_heavy": flag_or_blank(rain_mmh >= 15.0)
                    if rain_mmh is not None
                    else "",
                    "obs_rain_torrential": flag_or_blank(rain_mmh >= 30.0)
                    if rain_mmh is not None
                    else "",
                    "obs_storm": observed_storm,
                    "obs_gust70": flag_or_blank(gust >= 70.0) if gust is not None else "",
                    "obs_gust90": flag_or_blank(gust >= 90.0) if gust is not None else "",
                }
                rows.append(row)

    rows.sort(
        key=lambda r: (
            r["cycle_utc"],
            r["valid_utc"],
            r["station_id"],
            r["lead_hours"],
        )
    )
    audit["n_pairs"] = len(rows)
    audit["n_cycles"] = len(seen_cycles)
    if rows:
        audit["first_valid_utc"] = min(r["valid_utc"] for r in rows)
        audit["last_valid_utc"] = max(r["valid_utc"] for r in rows)
    return rows, audit


def write_pairs(path: Path, rows: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp")
    with tmp.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=STATION_CSV_FIELDS, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    tmp.replace(path)


def make_fixture(root: Path) -> tuple[Path, Path]:
    snapshots = root / "snapshots"
    surface = root / "surface"
    snapshots.mkdir(parents=True)
    surface.mkdir(parents=True)
    grid = {"bbox": [-60.0, -30.0, -50.0, -20.0], "nx": 5, "ny": 5}
    arrays = {
        "rain": [0] * 25,
        "rain_mmh": [0.0] * 25,
        "rain_torrential": [0] * 25,
        "storm": [0] * 25,
        "wind_gust": [0] * 25,
        "hail_proxy": [0] * 25,
        "flash_flood": [0] * 25,
    }
    # Grid index for lon=-55, lat=-25 on the 5x5 grid is row 2 col 2 -> 12.
    for key in ("rain", "storm", "flash_flood"):
        arrays[key][12] = 80
    arrays["rain_mmh"][12] = 22.5
    arrays["rain_torrential"][12] = 70
    payload = {
        "meta": {
            "data_mode": "live_gfs_gefs",
            "hazard_model_version": "qpf-v3-ecmwf-blend",
            "generated_utc": "2026-12-19T00:00:00Z",
            "forecast_hours": [1],
            "py_grid": grid,
        },
        "frames": {},
        "py_frames": {"1": arrays},
    }
    snap_path = snapshots / "mvp_20261219_000500Z.json.gz"
    with gzip.open(snap_path, "wt", encoding="utf-8") as handle:
        json.dump(payload, handle)
    # Older timestamp would be read first if present; same cycle must not duplicate.
    snap_path2 = snapshots / "mvp_20261219_001500Z.json.gz"
    with gzip.open(snap_path2, "wt", encoding="utf-8") as handle:
        json.dump(payload, handle)
    # Demo snapshot must be ignored.
    demo = dict(payload)
    demo["meta"] = dict(payload["meta"], data_mode="demo_fallback")
    with gzip.open(snapshots / "mvp_20261219_002500Z.json.gz", "wt", encoding="utf-8") as handle:
        json.dump(demo, handle)
    dmh = {
        "estaciones": {
            "TESTSFC": {
                "metadatos": {
                    "nombre": "Test Surface",
                    "latitud": -25.0,
                    "longitud": -55.0,
                },
                "ultima_observacion": {
                    "fecha": {"utc": "2026-12-19T01:05:00+0000"},
                    "precipitacion": {"valor": 3.0, "unidad_medida": "mm"},
                    "velocidad_viento": {"valor": 2.0, "unidad_medida": "m/s"},
                    "presion_qnh": {"valor": 1007.0},
                    "temperatura_aire": {"valor": 24.0},
                },
            }
        }
    }
    (surface / "dmh_emas_20261219_010522Z.json").write_text(
        json.dumps(dmh), encoding="utf-8"
    )
    ombg = [
        {
            "dateutc": 1797641700000,
            "dailyrainin": 1.06,
            "windspeedmph": 2.0,
            "windgustmph": 10.0,
            "winddir": 180,
            "baromrelin": 29.75,
            "tempf": 75.2,
            "humidity": 90,
            "date": "2026-12-19T00:55:00.000Z",
        },
        {
            "dateutc": 1797642000000,
            "dailyrainin": 1.43,
            "windspeedmph": 2.0,
            "windgustmph": 11.0,
            "winddir": 175,
            "baromrelin": 29.755,
            "tempf": 75.2,
            "humidity": 90,
            "date": "2026-12-19T01:00:00.000Z",
        },
        {
            "dateutc": 1797642300000,
            "dailyrainin": 1.71,
            "windspeedmph": 2.0,
            "windgustmph": 12.0,
            "winddir": 170,
            "baromrelin": 29.76,
            "tempf": 75.2,
            "humidity": 90,
            "date": "2026-12-19T01:05:00.000Z",
        },
    ]
    (surface / "ombg_20261219_010522Z.json").write_text(
        json.dumps(ombg), encoding="utf-8"
    )
    metar = (
        "METAR SGAS 190100Z 18010G20KT 9999 TSRA SCT020CB 24/22 Q1005\n"
    )
    (surface / "metar_20261219_010522Z.txt").write_text(metar, encoding="utf-8")
    return snapshots, surface


def run_selftest() -> int:
    with tempfile.TemporaryDirectory(prefix="ara-station-verify-") as tmp:
        root = Path(tmp)
        snapshots, surface = make_fixture(root)
        now = datetime(2026, 12, 19, 12, 0, tzinfo=timezone.utc)
        rows, audit = build_pairs(
            snapshots,
            surface,
            lookback_hours=48,
            tolerance_min=15,
            now=now,
        )
        assert audit["snapshots_used"] == 1, audit
        assert audit["snapshots_skipped_duplicate_cycle"] == 1, audit
        assert audit["snapshots_skipped_non_live"] == 1, audit
        test_rows = [r for r in rows if r["station_id"] == "TESTSFC"]
        assert len(test_rows) == 1, test_rows
        row = test_rows[0]
        assert row["grid_cell_lat"] == -25.0 and row["grid_cell_lon"] == -55.0
        assert row["forecast_rain"] == 80 and row["forecast_storm"] == 80
        assert row["forecast_rain_mmh"] == 22.5
        assert row["forecast_rain_torrential"] == 70
        assert row["hazard_model_version"] == "qpf-v3-ecmwf-blend"
        assert row["obs_rain_mmh"] == 18.0 and row["obs_rain_heavy"] == 1
        assert row["obs_rain_torrential"] == 0 and row["obs_storm"] == 1
        assert row["obs_delta_min"] == 5.0
        ombg_rows = [r for r in rows if r["station_id"] == "OMBG"]
        assert len(ombg_rows) == 1
        # Closest observation to 01:00Z is 01:00Z itself: 1.43 - 1.06 in over
        # the preceding 10 min = 0.37 in = 9.398 mm -> 56.39 mm/h.
        ombg_row = ombg_rows[0]
        assert ombg_row["obs_time_utc"].endswith("01:00:00Z")
        assert abs(float(ombg_row["obs_rain_10min_mm"]) - 9.4) < 0.02
        assert ombg_row["obs_rain_heavy"] == 1 and ombg_row["obs_gust90"] == 0
        metar_rows = [r for r in rows if r["station_id"] == "SGAS"]
        assert len(metar_rows) == 1
        assert metar_rows[0]["obs_gust_kmh"] == 37.0
        assert metar_rows[0]["obs_storm"] == 1
        # An observation outside the tolerance must produce no row.
        narrow, _ = build_pairs(
            snapshots,
            surface,
            lookback_hours=48,
            tolerance_min=2,
            now=now,
        )
        assert not any(r["station_id"] == "TESTSFC" for r in narrow)

        # A later versioned snapshot of the same cycle replaces an earlier
        # legacy (unversioned) snapshot for that cycle.
        snap2 = root / "snapshots2"
        shutil.copytree(snapshots, snap2)
        sample_path = snap2 / "mvp_20261219_000500Z.json.gz"
        with gzip.open(sample_path, "rt", encoding="utf-8") as handle:
            sample_payload = json.load(handle)
        legacy_payload = json.loads(json.dumps(sample_payload))
        legacy_payload["meta"]["generated_utc"] = "2026-12-18T23:00:00Z"
        legacy_payload["meta"]["forecast_hours"] = [2]
        legacy_payload["py_frames"] = {"2": legacy_payload["py_frames"]["1"]}
        legacy_payload["meta"].pop("hazard_model_version", None)
        versioned_payload = json.loads(json.dumps(sample_payload))
        versioned_payload["meta"]["generated_utc"] = "2026-12-18T23:00:00Z"
        versioned_payload["meta"]["forecast_hours"] = [2]
        versioned_payload["py_frames"] = {"2": versioned_payload["py_frames"]["1"]}
        with gzip.open(snap2 / "mvp_20261218_230500Z.json.gz", "wt", encoding="utf-8") as handle:
            json.dump(legacy_payload, handle)
        with gzip.open(snap2 / "mvp_20261218_231500Z.json.gz", "wt", encoding="utf-8") as handle:
            json.dump(versioned_payload, handle)
        rows2, audit2 = build_pairs(
            snap2,
            surface,
            lookback_hours=48,
            tolerance_min=15,
            now=now,
        )
        assert audit2["snapshots_upgraded_versioned_cycle"] == 1, audit2
        assert audit2["snapshots_used"] == 2, audit2
        assert audit2["hazard_model_versions"].get("qpf-v3-ecmwf-blend") == 2, audit2
        cycle3 = [r for r in rows2 if r["cycle_utc"] == "2026-12-18T23:00:00Z"]
        assert cycle3 and all(r["hazard_model_version"] == "qpf-v3-ecmwf-blend" for r in cycle3)
    print("build_station_verification.py --selftest: OK")
    return 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--selftest", action="store_true")
    p.add_argument("--snapshots-dir", default=str(ROOT / "datos/archive/snapshots"))
    p.add_argument("--surface-dir", default=str(ROOT / "datos/archive/surface"))
    p.add_argument("--out-csv", default=str(ROOT / "datos/outputs/station_verification_pairs.csv"))
    p.add_argument(
        "--meta-out", default=str(ROOT / "datos/outputs/station_verification_pairs_meta.json")
    )
    p.add_argument("--lookback-hours", type=float, default=48.0)
    p.add_argument("--tolerance-min", type=float, default=15.0)
    p.add_argument("--now-utc", default=None)
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.selftest:
        return run_selftest()
    now = parse_utc(args.now_utc) if args.now_utc else datetime.now(timezone.utc)
    if now is None:
        raise SystemExit("invalid --now-utc")
    rows, audit = build_pairs(
        Path(args.snapshots_dir),
        Path(args.surface_dir),
        lookback_hours=args.lookback_hours,
        tolerance_min=args.tolerance_min,
        now=now,
    )
    write_pairs(Path(args.out_csv), rows)
    meta_path = Path(args.meta_out)
    meta_path.parent.mkdir(parents=True, exist_ok=True)
    meta_path.write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(
        f"station verification pairs: {audit['n_pairs']} rows, "
        f"{audit['n_cycles']} cycles, {audit['stations_with_observations']} stations -> {args.out_csv}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
