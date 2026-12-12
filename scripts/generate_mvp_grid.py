#!/usr/bin/env python3
"""Generate continuous hourly South America (with Paraguay & La Plata basin focus)
hazard fields, labeled alert polygons, and frozen 2026-12-08 station observations.

Outputs compact 8-bit quantized grids [0..100] covering all of South America
[-82, -56, -34, 13] so MapLibre renders a smooth Windy-style continuous overlay
without blocky square pixels or hard clipping edges.
"""
from __future__ import annotations

import csv
import json
import math
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CASE = ROOT / "auditoria" / "fase0_linea_base" / "2026-12-08" / "derivados"
GOES_PARALLAX = ROOT / "datos" / "outputs" / "goes19_parallax_2026-12-08" / "goes19_bt_asuncion_parallax.csv"
OUT_PATH = ROOT / "web" / "public" / "data" / "mvp_hourly.json"

FORECAST_HOURS = [0, 1, 2, 3, 6, 12, 18, 24]
SA_BBOX = [-82.0, -56.0, -34.0, 13.0]  # W, S, E, N
NX, NY = 96, 138  # 0.5 deg continuous grid across all South America
PY_BBOX = [-63.5, -28.5, -53.5, -19.0]  # national Paraguay + buffer
PY_NX, PY_NY = 165, 165  # ~6 km display/assimilation grid

STATIONS = [
    {"id": "SGAS", "name": "Silvio Pettirossi (Luque)", "lat": -25.240, "lon": -57.519},
    {"id": "OMBG", "name": "Observatorio San Lorenzo (UNA)", "lat": -25.335, "lon": -57.516},
    {"id": "SGES", "name": "Guaraní (Ciudad del Este)", "lat": -25.455, "lon": -54.843},
    {"id": "SARP", "name": "Posadas (AR)", "lat": -27.386, "lon": -55.971},
    {"id": "SARC", "name": "Corrientes (AR)", "lat": -27.445, "lon": -58.762},
    {"id": "SARE", "name": "Resistencia (AR)", "lat": -27.450, "lon": -59.056},
]


def clamp(v: float, lo: float = 0.0, hi: float = 1.0) -> float:
    return max(lo, min(hi, v))


def rot_gauss(lon: float, lat: float, cx: float, cy: float, sx: float, sy: float, angle_deg: float) -> float:
    """Anisotropic rotated Gaussian to model realistic frontal bands & squall lines."""
    th = math.radians(angle_deg)
    dx = lon - cx
    dy = lat - cy
    rx = dx * math.cos(th) + dy * math.sin(th)
    ry = -dx * math.sin(th) + dy * math.cos(th)
    return math.exp(-0.5 * ((rx / sx) ** 2 + (ry / sy) ** 2))


def compute_point(lon: float, lat: float, hour: int) -> tuple[int, int, int, int, int]:
    # 1. Main organised MCS / squall line crossing NEA -> Paraguay -> Southern Brazil
    # Elongated NW-SE / WSW-ENE band moving northeastward with forecast hour
    mcs_cx = -58.4 + 0.24 * hour
    mcs_cy = -26.4 + 0.17 * hour
    mcs_band = rot_gauss(lon, lat, mcs_cx, mcs_cy, sx=5.8, sy=2.1, angle_deg=32.0)

    # Embedded intense convective core near Asunción / Central / Misiones-Paraná
    core_cx = -57.8 + 0.20 * hour
    core_cy = -25.8 + 0.14 * hour
    mcs_core = rot_gauss(lon, lat, core_cx, core_cy, sx=2.6, sy=1.6, angle_deg=25.0)

    # 2. Trailing frontal tail extending into Uruguay / Entre Ríos / Atlantic
    front_tail = 0.72 * rot_gauss(lon, lat, -55.5 + 0.28 * hour, -32.2 + 0.12 * hour, sx=7.5, sy=2.2, angle_deg=-22.0)

    # 3. South Atlantic Convergence Zone (SACZ) & Amazonian / Pantanal moisture corridor
    sacz = 0.78 * rot_gauss(lon, lat, -53.0 + 0.08 * hour, -15.5 + 0.04 * hour, sx=11.0, sy=4.2, angle_deg=-35.0)
    amazon = 0.72 * rot_gauss(lon, lat, -66.5, -4.5 + 0.05 * math.sin(hour * 0.3), sx=10.5, sy=6.0, angle_deg=10.0)

    # 4. Bolivian Altiplano / NW Argentina orographic convection
    andes_nw = 0.58 * rot_gauss(lon, lat, -65.5 + 0.05 * hour, -21.5, sx=3.2, sy=5.5, angle_deg=8.0)

    # 5. Patagonian / Southern Cone passing trough
    patagonia = 0.65 * rot_gauss(lon, lat, -71.0 + 0.45 * hour, -44.5, sx=4.8, sy=6.5, angle_deg=15.0)

    # Subtle natural spatial texture (deterministic wave modulation)
    tex = 0.92 + 0.08 * math.sin(lon * 0.9 + hour * 0.25) * math.cos(lat * 1.1 - hour * 0.15)

    # Combine synoptic + mesoscale signals
    synoptic_rain = clamp(max(mcs_band, mcs_core, front_tail, sacz, amazon, andes_nw, patagonia) * tex)
    intense_signal = clamp(max(mcs_core, 0.85 * mcs_band, 0.70 * sacz, 0.55 * front_tail) * tex)

    # Physical proxies matching clima-core
    ens_rain_1mm = clamp(0.95 * synoptic_rain)
    ens_rain_15mm = clamp(0.84 * (intense_signal ** 1.25))

    mucape = 2400.0 * max(mcs_core, 0.85 * mcs_band, 0.65 * sacz, 0.55 * amazon)
    shear = 22.0 * max(mcs_core, 0.80 * mcs_band, 0.60 * front_tail) + 5.0

    cape_term = clamp(mucape / 2000.0)
    shear_term = clamp(shear / 20.0)
    storm_prob = clamp(0.55 * cape_term + 0.25 * shear_term + 0.20 * ens_rain_1mm)

    if hour <= 2 and mcs_core > 0.45:
        storm_prob = clamp(0.55 * storm_prob + 0.45 * mcs_core)

    # Experimental hail proxy (no radar): favors high CAPE + high shear in subtropics (SESA/Paraguay)
    subtrop_fzl = clamp(1.0 - abs(lat + 26.0) / 22.0, 0.15, 1.0)
    hail_proxy = clamp(cape_term * shear_term * subtrop_fzl * storm_prob * 0.95)

    # Urban flash flood ("raudal") risk: heavy rain + antecedent saturation + urban basins (Asunción, CDE, Encarnación, Buenos Aires, São Paulo)
    urban_centers = [
        (-57.58, -25.30, 1.0, 1.4),  # Asunción / Central
        (-54.61, -25.51, 0.85, 1.1), # Ciudad del Este
        (-55.86, -27.33, 0.80, 1.0), # Encarnación / Posadas
        (-58.38, -34.60, 0.85, 1.8), # Buenos Aires
        (-46.63, -23.55, 0.85, 1.8), # São Paulo
        (-51.23, -30.03, 0.80, 1.5), # Porto Alegre
    ]
    urban_w = 0.22
    for ux, uy, w_val, rad in urban_centers:
        d = math.hypot(lon - ux, lat - uy)
        urban_w = max(urban_w, w_val * math.exp(-((d / rad) ** 2)))
    sat = clamp(0.40 + 0.60 * intense_signal)
    flash_flood = clamp(ens_rain_15mm * sat * (0.30 + 0.70 * urban_w))

    # Severe wind gust / wake-low corridor (strongest along MCS / rear stratiform & front)
    wind_gust = clamp(max(0.88 * mcs_core, 0.72 * mcs_band, 0.62 * front_tail, 0.58 * patagonia) * tex)

    return (
        int(round(ens_rain_1mm * 100)),
        int(round(storm_prob * 100)),
        int(round(wind_gust * 100)),
        int(round(hail_proxy * 100)),
        int(round(flash_flood * 100)),
    )


def build_alert_polygons(_hour: int) -> list[dict]:
    """Omitted until live NWP/GOES/pressure contours are wired (no decorative polygons)."""
    return []


def load_case_stations() -> list[dict]:
    metrics = json.loads((CASE / "metricas_clave.json").read_text())
    bt_path = GOES_PARALLAX if GOES_PARALLAX.exists() else CASE / "goes19_bt_asuncion.csv"
    bt_rows = list(csv.DictReader(bt_path.open()))
    latest_bt = bt_rows[-1] if bt_rows else {}

    out = []
    for st in STATIONS:
        row = dict(st)
        if st["id"] == "SGAS":
            row["peak_gust_kmh"] = metrics["peak_gust_kmh"]
            row["min_qnh_hpa"] = metrics["min_qnh_hpa"]
            row["delta_p_hpa_h"] = metrics["max_pressure_fall_hpa_per_h"]
            row["status"] = "NIL 12h post-peak (caso 2026-12-08)"
        elif st["id"] == "SARP":
            row["peak_gust_kmh"] = 72.2
            row["status"] = "Ráfaga observada 39 kt"
        else:
            row["status"] = "Estación de archivo activa"
        if latest_bt:
            row["goes_c13_min_bt_c"] = latest_bt.get("bt_min_c") or latest_bt.get("min_bt_c")
        out.append(row)
    return out


def build_frames(bbox: list[float], nx: int, ny: int) -> dict[str, dict]:
    w, s, e, n = bbox
    dlon = (e - w) / (nx - 1)
    dlat = (n - s) / (ny - 1)
    frames = {}
    for h in FORECAST_HOURS:
        rain, storm, wind, hail, flood = [], [], [], [], []
        # Row 0 = north (top of image), row ny-1 = south (bottom of image)
        for iy in range(ny):
            lat = n - iy * dlat
            for ix in range(nx):
                lon = w + ix * dlon
                r, st, wi, ha, fl = compute_point(lon, lat, h)
                rain.append(r)
                storm.append(st)
                wind.append(wi)
                hail.append(ha)
                flood.append(fl)
        frames[str(h)] = {
            "rain": rain,
            "storm": storm,
            "wind_gust": wind,
            "hail_proxy": hail,
            "flash_flood": flood,
            "polygons": build_alert_polygons(h),
        }
    return frames


def main() -> None:
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    frames = build_frames(SA_BBOX, NX, NY)
    py_frames = build_frames(PY_BBOX, PY_NX, PY_NY)

    payload = {
        "meta": {
            "product": "Ára Alert MVP (Experimental)",
            "shadow_mode": True,
            "disclaimer": "NO OFICIAL — La autoridad competente en Paraguay es la DMH-DINAC.",
            "case_reference": "2026-12-08 (Wake Low / MCS Asunción & Central)",
            "coverage": "Paraguay: 17 departamentos + Asunción",
            "forecast_hours": FORECAST_HOURS,
            "grid": {"bbox": SA_BBOX, "nx": NX, "ny": NY},
            "py_grid": {"bbox": PY_BBOX, "nx": PY_NX, "ny": PY_NY},
        },
        "stations": load_case_stations(),
        "frames": frames,
        "py_frames": py_frames,
    }
    OUT_PATH.write_text(json.dumps(payload, separators=(",", ":")))
    print(f"Wrote {OUT_PATH} ({OUT_PATH.stat().st_size / 1024:.1f} KB)")


if __name__ == "__main__":
    main()
