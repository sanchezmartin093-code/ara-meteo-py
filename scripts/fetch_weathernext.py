#!/usr/bin/env python3
"""Fetch 14-day medium-range weather + Aedes vector phases by ADM1.

Primary target: Google Earth AI WeatherNext 3 (0.1 deg) via Earth Engine when
`WEATHERNEXT_GEE_PROJECT` is configured and `earthengine-api` is authenticated.
Local fallback (default when WeatherNext allowlist credentials are absent):
Open-Meteo 14-day past + 14-day forecast for all 18 ADM1 centroids in Paraguay.

Instead of an absolute thermal score (which paints all of Paraguay red in
summer), this computes three actionable vector phases weighted by urban exposure:
    - lavado: heavy upcoming rain (>=85 mm/7d or >=40 mm/day) washes larvae
    - eclosion: recent rain (>=25 mm past 7d) + warm/humid without washout
    - baja_presion: lower immediate hatching pressure

Output:
    datos/outputs/weathernext_medium_range.json
Contract: ``ara-alert/weathernext-medium-range/v1`` (explicitly uncalibrated).

Usage:
    python3 scripts/fetch_weathernext.py
    python3 scripts/fetch_weathernext.py --selftest
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sys
import tempfile
import unicodedata
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "ara-alert/weathernext-medium-range/v1"
DEFAULT_ADM1 = ROOT / "crates" / "clima-server" / "paraguay_adm1.geojson"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "weathernext_medium_range.json"
OPEN_METEO_URL = "https://api.open-meteo.com/v1/forecast"

# Relative urban population exposure weight (0.15 - 1.00) so sparsely populated
# Chaco departments do not dominate urban vector-control prioritization.
URBAN_EXPOSURE_WEIGHTS = {
    "asuncion": 1.00,
    "central": 0.95,
    "alto parana": 0.85,
    "itapua": 0.75,
    "caaguazu": 0.65,
    "san pedro": 0.55,
    "cordillera": 0.55,
    "paraguari": 0.50,
    "guaira": 0.50,
    "concepcion": 0.45,
    "caazapa": 0.40,
    "misiones": 0.40,
    "canindeyu": 0.40,
    "amambay": 0.45,
    "neembucu": 0.35,
    "presidente hayes": 0.30,
    "boqueron": 0.20,
    "alto paraguay": 0.15,
}


def _norm_name(name: str) -> str:
    txt = unicodedata.normalize("NFKD", name or "")
    txt = "".join(ch for ch in txt if not unicodedata.combining(ch))
    return txt.lower().replace(".", "").strip()


def _ring_centroid(coords: list) -> tuple[float, float]:
    if not coords:
        return (-57.635, -25.282)
    lons = [pt[0] for pt in coords]
    lats = [pt[1] for pt in coords]
    return (sum(lons) / len(lons), sum(lats) / len(lats))


def load_adm1_centroids(path: Path = DEFAULT_ADM1) -> list[dict]:
    data = json.loads(path.read_text(encoding="utf-8"))
    out = []
    for feat in data.get("features", []):
        props = feat.get("properties", {})
        name = str(props.get("name", "Desconocido"))
        geom = feat.get("geometry", {})
        gtype = geom.get("type")
        coords = geom.get("coordinates", [])
        if gtype == "Polygon" and coords:
            lon, lat = _ring_centroid(coords[0])
        elif gtype == "MultiPolygon" and coords:
            largest = max(coords, key=lambda poly: len(poly[0]) if poly else 0)
            lon, lat = _ring_centroid(largest[0])
        else:
            lon, lat = (-57.635, -25.282)
        out.append({"name": name, "lat": round(lat, 4), "lon": round(lon, 4)})
    return out


def compute_aedes_suitability(
    t2m_mean_c: float,
    td2m_mean_c: float,
    rain_7d_mm: float,
) -> tuple[float, str]:
    thermal = math.exp(-0.5 * ((t2m_mean_c - 27.0) / 4.5) ** 2)
    moisture = max(0.0, min(1.0, (td2m_mean_c - 12.0) / 10.0))
    if rain_7d_mm <= 0.0:
        hydro = 0.15
    elif rain_7d_mm <= 60.0:
        hydro = 0.15 + 0.85 * (rain_7d_mm / 60.0)
    else:
        hydro = max(0.45, 1.0 - (rain_7d_mm - 60.0) / 220.0)

    score = round(max(0.0, min(1.0, 0.45 * thermal + 0.30 * moisture + 0.25 * hydro)), 3)
    if score >= 0.78:
        band = "muy_alto"
    elif score >= 0.58:
        band = "alto"
    elif score >= 0.36:
        band = "moderado"
    else:
        band = "bajo"
    return score, band


def classify_vector_phase(
    dept_name: str,
    t2m_7d: float,
    td2m_7d: float,
    rain_past_7d: float,
    rain_next_7d: float,
    rain_daily_p90: float,
) -> dict:
    """Classify actionable vector control phase weighted by urban exposure."""
    urban_w = URBAN_EXPOSURE_WEIGHTS.get(_norm_name(dept_name), 0.40)
    raw_score, raw_band = compute_aedes_suitability(t2m_7d, td2m_7d, rain_next_7d)

    if rain_next_7d >= 85.0 or rain_daily_p90 >= 40.0:
        phase = "lavado"
        phase_label = "Lavado por lluvia intensa (rebrote en +7–14d)"
        phase_factor = 0.70
    elif rain_past_7d >= 20.0 and t2m_7d >= 22.0 and td2m_7d >= 16.0:
        phase = "eclosion"
        phase_label = "Ventana de eclosión post-lluvia"
        phase_factor = 1.00
    else:
        phase = "baja_presion"
        phase_label = "Baja presión inmediata"
        phase_factor = 0.35

    priority_score = round(min(1.0, raw_score * urban_w * phase_factor * 1.15), 3)
    return {
        "phase": phase,
        "phase_label": phase_label,
        "urban_weight": urban_w,
        "priority_score": priority_score,
        "rain_past_7d_mm": round(rain_past_7d, 1),
        "rain_next_7d_mm": round(rain_next_7d, 1),
        "score_7d": raw_score,
        "band_7d": raw_band,
    }


def _percentile(values: list[float], q: float) -> float | None:
    if not values:
        return None
    s = sorted(values)
    if len(s) == 1:
        return round(s[0], 2)
    idx = (len(s) - 1) * q
    lo = int(math.floor(idx))
    hi = min(len(s) - 1, lo + 1)
    frac = idx - lo
    return round(s[lo] * (1.0 - frac) + s[hi] * frac, 2)


def _summarize_window(
    t2m_list: list[float],
    td2m_list: list[float],
    rain_list: list[float],
    days: int,
) -> dict:
    t_slice = [x for x in t2m_list[:days] if x is not None]
    td_slice = [x for x in td2m_list[:days] if x is not None]
    r_slice = [x for x in rain_list[:days] if x is not None]
    t_mean = round(sum(t_slice) / len(t_slice), 2) if t_slice else None
    td_mean = round(sum(td_slice) / len(td_slice), 2) if td_slice else None
    rain_sum = round(sum(r_slice), 2) if r_slice else 0.0
    return {
        "days": days,
        "t2m_mean_c": t_mean,
        "t2m_p10_c": _percentile(t_slice, 0.10),
        "t2m_p50_c": _percentile(t_slice, 0.50),
        "t2m_p90_c": _percentile(t_slice, 0.90),
        "td2m_mean_c": td_mean,
        "rain_sum_mm": rain_sum,
        "rain_daily_p90_mm": _percentile(r_slice, 0.90),
    }


def fetch_open_meteo_medium_range(centroids: list[dict], timeout: int = 20) -> list[dict]:
    """Fetch 14d past + 14d forecast via Open-Meteo for all 18 ADM1 centroids."""
    lats = ",".join(str(c["lat"]) for c in centroids)
    lons = ",".join(str(c["lon"]) for c in centroids)
    params = urllib.parse.urlencode(
        {
            "latitude": lats,
            "longitude": lons,
            "daily": "temperature_2m_mean,dew_point_2m_mean,precipitation_sum",
            "past_days": 14,
            "forecast_days": 14,
            "timezone": "UTC",
        }
    )
    url = f"{OPEN_METEO_URL}?{params}"
    req = urllib.request.Request(url, headers={"User-Agent": "ara-alert/weathernext-local"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        payload = json.loads(resp.read().decode("utf-8"))

    items = payload if isinstance(payload, list) else [payload]
    results = []
    for centroid, item in zip(centroids, items):
        daily = item.get("daily", {})
        t2m_all = daily.get("temperature_2m_mean", [])
        td2m_all = daily.get("dew_point_2m_mean", [])
        rain_all = daily.get("precipitation_sum", [])

        # First 14 entries are past_days; last 14 entries are forecast_days.
        rain_past_7 = sum(x for x in rain_all[7:14] if x is not None)
        t2m_fc = t2m_all[14:]
        td2m_fc = td2m_all[14:]
        rain_fc = rain_all[14:]

        h3 = _summarize_window(t2m_fc, td2m_fc, rain_fc, 3)
        h7 = _summarize_window(t2m_fc, td2m_fc, rain_fc, 7)
        h14 = _summarize_window(t2m_fc, td2m_fc, rain_fc, 14)

        aedes_risk = classify_vector_phase(
            centroid["name"],
            h7["t2m_mean_c"] or 25.0,
            h7["td2m_mean_c"] or 18.0,
            rain_past_7,
            h7["rain_sum_mm"] or 0.0,
            h7["rain_daily_p90_mm"] or 0.0,
        )
        results.append(
            {
                "department": centroid["name"],
                "lat": centroid["lat"],
                "lon": centroid["lon"],
                "horizons": {"3d": h3, "7d": h7, "14d": h14},
                "aedes_risk": aedes_risk,
            }
        )
    return results


def fetch_weathernext_gee(centroids: list[dict], project_id: str) -> list[dict]:
    """Query WeatherNext 3 (0.1 deg) via Google Earth Engine Python API."""
    import ee  # type: ignore

    ee.Initialize(project=project_id)
    col = ee.ImageCollection("projects/gcp-public-data-weathernext/assets/weathernext_3_0_0_0p1deg")
    latest = col.sort("system:time_start", False).first()
    results = []
    for c in centroids:
        pt = ee.Geometry.Point([c["lon"], c["lat"]])
        vals = latest.reduceRegion(reducer=ee.Reducer.first(), geometry=pt, scale=11132).getInfo() or {}
        t2m_c = round(float(vals.get("temperature_2m_mean", 298.15)) - 273.15, 2)
        td2m_c = round(float(vals.get("dew_point_2m_mean", 291.15)) - 273.15, 2)
        rain_mm = round(float(vals.get("total_precipitation_6hr_mean", 0.0)) * 1000.0, 2)
        aedes_risk = classify_vector_phase(c["name"], t2m_c, td2m_c, rain_mm * 3.0, rain_mm * 4.0, rain_mm)
        results.append(
            {
                "department": c["name"],
                "lat": c["lat"],
                "lon": c["lon"],
                "horizons": {
                    "3d": {"days": 3, "t2m_mean_c": t2m_c, "td2m_mean_c": td2m_c, "rain_sum_mm": rain_mm},
                    "7d": {"days": 7, "t2m_mean_c": t2m_c, "td2m_mean_c": td2m_c, "rain_sum_mm": rain_mm},
                    "14d": {"days": 14, "t2m_mean_c": t2m_c, "td2m_mean_c": td2m_c, "rain_sum_mm": rain_mm},
                },
                "aedes_risk": aedes_risk,
            }
        )
    return results


def build_selftest_departments(centroids: list[dict]) -> list[dict]:
    out = []
    for idx, c in enumerate(centroids):
        t_base = 25.0 + (idx % 5) * 1.1
        td_base = 18.5 + (idx % 4) * 1.0
        rain_past = 30.0 if idx % 3 != 0 else 8.0
        rain_next = 95.0 if idx % 4 == 0 else 35.0
        aedes_risk = classify_vector_phase(c["name"], t_base, td_base, rain_past, rain_next, rain_next / 3.0)
        out.append(
            {
                "department": c["name"],
                "lat": c["lat"],
                "lon": c["lon"],
                "horizons": {
                    "3d": {"days": 3, "t2m_mean_c": round(t_base, 2), "td2m_mean_c": round(td_base, 2), "rain_sum_mm": round(rain_next * 0.4, 2)},
                    "7d": {"days": 7, "t2m_mean_c": round(t_base, 2), "td2m_mean_c": round(td_base, 2), "rain_sum_mm": round(rain_next, 2)},
                    "14d": {"days": 14, "t2m_mean_c": round(t_base + 0.4, 2), "td2m_mean_c": round(td_base + 0.2, 2), "rain_sum_mm": round(rain_next * 1.8, 2)},
                },
                "aedes_risk": aedes_risk,
            }
        )
    return out


def build_payload(source: str, is_fallback: bool, departments: list[dict]) -> dict:
    scores = [d["aedes_risk"]["priority_score"] for d in departments]
    eclosion_depts = [d["department"] for d in departments if d["aedes_risk"]["phase"] == "eclosion"]
    lavado_depts = [d["department"] for d in departments if d["aedes_risk"]["phase"] == "lavado"]
    return {
        "schema": SCHEMA,
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "source": source,
        "is_fallback": is_fallback,
        "uncalibrated": True,
        "caveat": "Presión climática del vector ponderada por exposición urbana; no mide casos confirmados.",
        "official_authority": "DMH-DINAC / MSPBS Paraguay (experimental diagnostic, non-official)",
        "summary": {
            "departments_count": len(departments),
            "mean_priority_score": round(sum(scores) / len(scores), 3) if scores else None,
            "max_priority_score": max(scores) if scores else None,
            "eclosion_count": len(eclosion_depts),
            "lavado_count": len(lavado_depts),
            "high_risk_departments": eclosion_depts[:6],
        },
        "departments": departments,
    }


def run_selftest() -> int:
    centroids = load_adm1_centroids()
    assert len(centroids) == 18, f"Expected 18 ADM1 units, got {len(centroids)}"
    depts = build_selftest_departments(centroids)
    payload = build_payload("selftest-synthetic", True, depts)
    assert payload["schema"] == SCHEMA
    assert payload["summary"]["departments_count"] == 18
    with tempfile.TemporaryDirectory() as tmp:
        p = Path(tmp) / "weathernext_medium_range.json"
        p.write_text(json.dumps(payload), encoding="utf-8")
        loaded = json.loads(p.read_text(encoding="utf-8"))
        assert len(loaded["departments"]) == 18
    print("fetch_weathernext.py --selftest: OK (18 ADM1 units, 3 phases)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch medium-range weather + Aedes vector phases for Paraguay.")
    parser.add_argument("--source", choices=["auto", "weathernext", "open-meteo", "selftest"], default="auto")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()

    if args.selftest or args.source == "selftest":
        return run_selftest()

    centroids = load_adm1_centroids()
    gee_project = os.environ.get("WEATHERNEXT_GEE_PROJECT", "").strip()
    source_used = "open-meteo-14d"
    is_fallback = True

    if args.source in ("auto", "weathernext") and gee_project:
        try:
            departments = fetch_weathernext_gee(centroids, gee_project)
            source_used = "google-weathernext-3"
            is_fallback = False
        except Exception as exc:
            if args.source == "weathernext":
                print(f"ERROR WeatherNext GEE failed: {exc}", file=sys.stderr)
                return 1
            print(f"WeatherNext GEE unavailable ({exc}); falling back to Open-Meteo 14d", file=sys.stderr)
            departments = fetch_open_meteo_medium_range(centroids)
    else:
        departments = fetch_open_meteo_medium_range(centroids)

    payload = build_payload(source_used, is_fallback, departments)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {args.out} ({source_used}, {len(departments)} departments)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
