#!/usr/bin/env python3
"""Fetch 7-day riverine flood forecasts + 92-day baseline for Paraguay & Parana.

Primary target: Google Flood Forecasting API (`floodforecasting.googleapis.com`)
when `GOOGLE_FLOOD_API_KEY` is configured.
Local fallback (default when Google Flood API key is absent): Open-Meteo Flood
API (GloFAS v4, 92-day historical baseline + 7-day forecast) for 8 key stations
on the Paraguay and Parana rivers, snapped to the main river channel (3x3 max).

Output:
    datos/outputs/flood_gauges.json
Contract: ``ara-alert/flood-gauges/v1`` (explicitly uncalibrated).

Usage:
    python3 scripts/fetch_flood_gauges.py
    python3 scripts/fetch_flood_gauges.py --selftest
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile
import urllib.parse
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/flood-gauges/v1"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "flood_gauges.json"
OPEN_METEO_FLOOD_URL = "https://flood-api.open-meteo.com/v1/flood"
GOOGLE_FLOOD_BASE = "https://floodforecasting.googleapis.com/v1"

PARAGUAY_RIVER_STATIONS = [
    {"id": "py-bahia-negra", "name": "Bahía Negra", "river": "Río Paraguay", "lat": -20.228, "lon": -58.167},
    {"id": "py-concepcion", "name": "Concepción", "river": "Río Paraguay", "lat": -23.406, "lon": -57.445},
    {"id": "py-asuncion", "name": "Asunción (Puerto)", "river": "Río Paraguay", "lat": -25.276, "lon": -57.641},
    {"id": "py-alberdi", "name": "Alberdi", "river": "Río Paraguay", "lat": -26.167, "lon": -58.133},
    {"id": "py-pilar", "name": "Pilar", "river": "Río Paraguay", "lat": -26.867, "lon": -58.300},
    {"id": "py-salto-guaira", "name": "Salto del Guairá", "river": "Río Paraná", "lat": -24.062, "lon": -54.307},
    {"id": "py-cde", "name": "Ciudad del Este", "river": "Río Paraná", "lat": -25.509, "lon": -54.602},
    {"id": "py-encarnacion", "name": "Encarnación", "river": "Río Paraná", "lat": -27.330, "lon": -55.867},
]


def classify_anomaly(ratio: float | None) -> str:
    if ratio is None:
        return "sin_datos"
    if ratio >= 1.80:
        return "crecida_alta"
    if ratio >= 1.35:
        return "alerta"
    if ratio >= 1.15:
        return "vigilancia"
    return "normal"


def classify_trend(values: list[float]) -> str:
    if len(values) < 2:
        return "estable"
    delta_pct = (values[-1] - values[0]) / max(values[0], 1e-3)
    if delta_pct >= 0.08:
        return "subiendo"
    if delta_pct <= -0.08:
        return "bajando"
    return "estable"


def build_human_summary(
    status: str,
    pct_above: int | None,
    trend: str,
    peak_day_offset: int,
) -> str:
    level_txt = {
        "crecida_alta": "Crecida alta",
        "alerta": "Nivel en alerta",
        "vigilancia": "Nivel en vigilancia",
        "normal": "Nivel normal",
        "sin_datos": "Sin datos suficientes",
    }.get(status, "Nivel normal")

    if pct_above is not None:
        sign = "+" if pct_above >= 0 else ""
        pct_txt = f" ({sign}{pct_above}% vs. media 90d)"
    else:
        pct_txt = ""

    if peak_day_offset <= 0:
        peak_txt = "pico reciente o actual"
    elif peak_day_offset == 1:
        peak_txt = "pico estimado mañana"
    else:
        peak_txt = f"pico estimado en {peak_day_offset} días"

    return f"{level_txt}{pct_txt}; tendencia {trend}, {peak_txt}."


def fetch_glofas_stations(timeout: int = 25) -> list[dict]:
    """Fetch 92-day GloFAS v4 history + 7-day forecast via Open-Meteo."""
    offsets = [-0.05, 0.0, 0.05]
    candidates = []
    for s_idx, s in enumerate(PARAGUAY_RIVER_STATIONS):
        for dlat in offsets:
            for dlon in offsets:
                candidates.append((s_idx, round(s["lat"] + dlat, 4), round(s["lon"] + dlon, 4)))

    lats = ",".join(str(c[1]) for c in candidates)
    lons = ",".join(str(c[2]) for c in candidates)
    params = urllib.parse.urlencode(
        {
            "latitude": lats,
            "longitude": lons,
            "daily": "river_discharge,river_discharge_p25,river_discharge_p75,river_discharge_max",
            "past_days": 92,
            "forecast_days": 7,
        }
    )
    url = f"{OPEN_METEO_FLOOD_URL}?{params}"
    req = urllib.request.Request(url, headers={"User-Agent": "ara-alert/flood-gauges-local"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        payload = json.loads(resp.read().decode("utf-8"))

    items = payload if isinstance(payload, list) else [payload]
    best_by_station: dict[int, tuple[float, float, float, dict]] = {}
    for (s_idx, clat, clon), item in zip(candidates, items):
        q_vals = item.get("daily", {}).get("river_discharge", [])
        past = [v for v in q_vals[:-7] if v is not None]
        mean_q = sum(past) / len(past) if past else -1.0
        prev = best_by_station.get(s_idx)
        if prev is None or mean_q > prev[0]:
            best_by_station[s_idx] = (mean_q, clat, clon, item)

    gauges = []
    for s_idx, station in enumerate(PARAGUAY_RIVER_STATIONS):
        _, snap_lat, snap_lon, item = best_by_station[s_idx]
        daily = item.get("daily", {})
        dates = daily.get("time", [])
        q_vals = daily.get("river_discharge", [])
        q_p25 = daily.get("river_discharge_p25", [])
        q_p75 = daily.get("river_discharge_p75", [])
        q_max = daily.get("river_discharge_max", [])

        past = [v for v in q_vals[:-7] if v is not None]
        fc = [v for v in q_vals[-7:] if v is not None]
        baseline_long = round(sum(past) / len(past), 2) if past else None
        fc_mean = round(sum(fc) / len(fc), 2) if fc else None
        fc_peak = round(max(fc), 2) if fc else None
        peak_day_offset = (fc.index(max(fc)) + 1) if fc else 0

        ratio = (
            round(fc_peak / baseline_long, 2)
            if (fc_peak is not None and baseline_long and baseline_long > 0)
            else None
        )
        pct_above = round((ratio - 1.0) * 100) if ratio is not None else None
        status = classify_anomaly(ratio)
        trend = classify_trend(fc)

        # Keep 22-day window (-15d .. today .. +7d) for interactive timeline & SVG chart.
        win_start = max(0, len(dates) - 22)
        today_idx = len(dates) - 7
        timeline = []
        for idx in range(win_start, len(dates)):
            q_val = q_vals[idx] if idx < len(q_vals) else None
            r_day = (
                round(q_val / baseline_long, 2)
                if (q_val is not None and baseline_long and baseline_long > 0)
                else None
            )
            timeline.append(
                {
                    "date": dates[idx],
                    "day_offset": idx - today_idx,
                    "is_forecast": idx >= today_idx,
                    "discharge_m3s": round(q_val, 2) if q_val is not None else None,
                    "p25_m3s": round(q_p25[idx], 2) if (idx < len(q_p25) and q_p25[idx] is not None) else None,
                    "p75_m3s": round(q_p75[idx], 2) if (idx < len(q_p75) and q_p75[idx] is not None) else None,
                    "max_m3s": round(q_max[idx], 2) if (idx < len(q_max) and q_max[idx] is not None) else None,
                    "ratio": r_day,
                    "status": classify_anomaly(r_day),
                }
            )

        gauges.append(
            {
                "id": station["id"],
                "name": station["name"],
                "river": station["river"],
                "lat": station["lat"],
                "lon": station["lon"],
                "snapped_lat": snap_lat,
                "snapped_lon": snap_lon,
                "baseline_long_m3s": baseline_long,
                "baseline_30d_m3s": baseline_long,
                "forecast_7d_mean_m3s": fc_mean,
                "forecast_7d_peak_m3s": fc_peak,
                "peak_day_offset": peak_day_offset,
                "pct_above_baseline": pct_above,
                "anomaly_ratio": ratio,
                "status": status,
                "trend": trend,
                "human_summary": build_human_summary(status, pct_above, trend, peak_day_offset),
                "timeline": timeline,
                "daily_forecast": [t for t in timeline if t["is_forecast"]],
            }
        )
    return gauges


def fetch_google_flood_api(api_key: str, timeout: int = 20) -> list[dict]:
    """Query Google Flood Forecasting API for Paraguay bounding box."""
    search_url = f"{GOOGLE_FLOOD_BASE}/gauges:searchGaugesByArea?key={urllib.parse.quote(api_key)}"
    body = json.dumps(
        {
            "area": {
                "southwest": {"latitude": -27.7, "longitude": -62.7},
                "northeast": {"latitude": -19.2, "longitude": -54.2},
            }
        }
    ).encode("utf-8")
    req = urllib.request.Request(
        search_url,
        data=body,
        headers={"Content-Type": "application/json", "User-Agent": "ara-alert/flood-gauges-local"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        search_res = json.loads(resp.read().decode("utf-8"))

    gauges = []
    for g in search_res.get("gauges", [])[:20]:
        loc = g.get("location", {})
        gauges.append(
            {
                "id": g.get("gaugeId", "unknown"),
                "name": g.get("siteName", g.get("gaugeId", "Estación")),
                "river": g.get("river", "Cuenca Paraguay/Paraná"),
                "lat": loc.get("latitude"),
                "lon": loc.get("longitude"),
                "snapped_lat": loc.get("latitude"),
                "snapped_lon": loc.get("longitude"),
                "baseline_long_m3s": None,
                "baseline_30d_m3s": None,
                "forecast_7d_mean_m3s": None,
                "forecast_7d_peak_m3s": None,
                "peak_day_offset": 0,
                "pct_above_baseline": None,
                "anomaly_ratio": None,
                "status": "normal",
                "trend": "estable",
                "human_summary": "Estación oficial de Google Flood Forecasting.",
                "timeline": [],
                "daily_forecast": [],
            }
        )
    return gauges


def build_selftest_gauges() -> list[dict]:
    gauges = []
    base_date = datetime(2026, 12, 17, tzinfo=timezone.utc)
    for i, s in enumerate(PARAGUAY_RIVER_STATIONS):
        base = 1800.0 + i * 350.0
        peak = round(base * (1.05 + (i % 3) * 0.25), 2)
        ratio = round(peak / base, 2)
        status = classify_anomaly(ratio)
        trend = "subiendo" if ratio >= 1.15 else "estable"
        timeline = []
        for off in range(-15, 7):
            q = round(base * (1.0 + 0.02 * max(0, off + 5)), 2)
            r_day = round(q / base, 2)
            timeline.append(
                {
                    "date": (base_date + timedelta(days=off)).strftime("%Y-%m-%d"),
                    "day_offset": off,
                    "is_forecast": off >= 0,
                    "discharge_m3s": q,
                    "p25_m3s": round(q * 0.9, 2),
                    "p75_m3s": round(q * 1.12, 2),
                    "max_m3s": round(q * 1.18, 2),
                    "ratio": r_day,
                    "status": classify_anomaly(r_day),
                }
            )
        gauges.append(
            {
                "id": s["id"],
                "name": s["name"],
                "river": s["river"],
                "lat": s["lat"],
                "lon": s["lon"],
                "snapped_lat": s["lat"],
                "snapped_lon": s["lon"],
                "baseline_long_m3s": base,
                "baseline_30d_m3s": base,
                "forecast_7d_mean_m3s": round(base * 1.08, 2),
                "forecast_7d_peak_m3s": peak,
                "peak_day_offset": 4,
                "pct_above_baseline": round((ratio - 1.0) * 100),
                "anomaly_ratio": ratio,
                "status": status,
                "trend": trend,
                "human_summary": build_human_summary(status, round((ratio - 1.0) * 100), trend, 4),
                "timeline": timeline,
                "daily_forecast": [t for t in timeline if t["is_forecast"]],
            }
        )
    return gauges


def build_payload(source: str, is_fallback: bool, gauges: list[dict]) -> dict:
    elevated = [g["name"] for g in gauges if g["status"] in ("vigilancia", "alerta", "crecida_alta")]
    return {
        "schema": SCHEMA,
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "source": source,
        "is_fallback": is_fallback,
        "uncalibrated": True,
        "official_authority": "DMH-DINAC / ANNP Paraguay (experimental diagnostic, non-official)",
        "summary": {
            "gauges_count": len(gauges),
            "elevated_count": len(elevated),
            "elevated_stations": elevated,
            "day_offsets": list(range(-15, 7)),
        },
        "gauges": gauges,
    }


def run_selftest() -> int:
    gauges = build_selftest_gauges()
    payload = build_payload("selftest-synthetic", True, gauges)
    assert payload["schema"] == SCHEMA
    assert payload["summary"]["gauges_count"] == 8
    assert len(gauges[0]["timeline"]) == 22
    with tempfile.TemporaryDirectory() as tmp:
        p = Path(tmp) / "flood_gauges.json"
        p.write_text(json.dumps(payload), encoding="utf-8")
        loaded = json.loads(p.read_text(encoding="utf-8"))
        assert len(loaded["gauges"]) == 8
    print("fetch_flood_gauges.py --selftest: OK (8 river stations, 22-day timeline)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch 7-day riverine flood forecasts for Paraguay.")
    parser.add_argument("--source", choices=["auto", "google-flood", "glofas", "selftest"], default="auto")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest or args.source == "selftest":
        return run_selftest()

    api_key = os.environ.get("GOOGLE_FLOOD_API_KEY", "").strip()
    source_used = "open-meteo-glofas-v4"
    is_fallback = True

    if args.source in ("auto", "google-flood") and api_key:
        try:
            gauges = fetch_google_flood_api(api_key)
            source_used = "google-flood-forecasting-v1"
            is_fallback = False
        except Exception as exc:
            if args.source == "google-flood":
                print(f"ERROR Google Flood API failed: {exc}", file=sys.stderr)
                return 1
            print(f"Google Flood API unavailable ({exc}); falling back to GloFAS v4", file=sys.stderr)
            gauges = fetch_glofas_stations()
    else:
        gauges = fetch_glofas_stations()

    payload = build_payload(source_used, is_fallback, gauges)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {args.out} ({source_used}, {len(gauges)} gauges)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
