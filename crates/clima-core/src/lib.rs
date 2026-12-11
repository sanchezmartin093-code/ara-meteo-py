//! Pure-Rust meteorological domain types, GOES-19 Fixed Grid projection,
//! wake-low pressure tendency detector, and hourly hazard proxies.

use geo::{Contains, Coord, LineString, Polygon};
use serde::{Deserialize, Serialize};

/// Bounding box in EPSG:4326 [west, south, east, north].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BBox {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl BBox {
    pub const SOUTH_AMERICA_MACRO: Self = Self {
        west: -82.0,
        south: -56.0,
        east: -34.0,
        north: 13.0,
    };

    pub const PARAGUAY_FOCUS: Self = Self {
        west: -63.5,
        south: -30.5,
        east: -52.5,
        north: -19.5,
    };
}

/// Hourly hazard probabilities / experimental proxies [0.0 .. 1.0].
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct HazardCell {
    pub rain_prob: f32,
    pub storm_prob: f32,
    pub hail_proxy: f32,
    pub flash_flood_risk: f32,
    pub wind_gust_prob: f32,
}

/// Physical inputs for a single grid cell and forecast hour.
#[derive(Debug, Clone, Copy)]
pub struct CellInputs {
    /// Ensemble fraction exceeding >= 1 mm/h (0..1)
    pub ens_rain_1mm: f32,
    /// Ensemble fraction exceeding >= 15 mm/h (0..1)
    pub ens_rain_15mm: f32,
    /// MUCAPE (J/kg)
    pub mucape_j_kg: f32,
    /// 0-6 km bulk wind shear (m/s)
    pub shear_0_6km_ms: f32,
    /// Freezing level height (m AGL)
    pub freezing_level_m: f32,
    /// Antecedent 24h precipitation (mm)
    pub antecedent_rain_24h_mm: f32,
    /// Static urban basin susceptibility weight (0..1)
    pub urban_basin_weight: f32,
    /// Ensemble fraction with 10m gust >= 70 km/h (0..1)
    pub ens_gust_70kmh: f32,
    /// Optional GOES-19 IR 10.3 um brightness temp (K)
    pub goes_bt_k: Option<f32>,
    /// Optional GLM flash density (flashes / 10 min / cell)
    pub glm_flashes: Option<f32>,
}

/// Compute hourly hazard probabilities and experimental proxies (no radar).
pub fn compute_hazard_cell(x: CellInputs) -> HazardCell {
    let rain_prob = x.ens_rain_1mm.clamp(0.0, 1.0);

    // Storm probability combines CAPE/shear environment with live GOES/GLM if present
    let cape_term = (x.mucape_j_kg / 2000.0).clamp(0.0, 1.0);
    let shear_term = (x.shear_0_6km_ms / 20.0).clamp(0.0, 1.0);
    let mut storm_prob = (0.55 * cape_term + 0.25 * shear_term + 0.20 * x.ens_rain_1mm).clamp(0.0, 1.0);

    if let (Some(bt_k), Some(flashes)) = (x.goes_bt_k, x.glm_flashes) {
        let cold_top = ((240.0 - bt_k) / 40.0).clamp(0.0, 1.0); // < 213 K (-60 C) boosts
        let glm_boost = (flashes / 10.0).clamp(0.0, 1.0);
        storm_prob = (0.5 * storm_prob + 0.3 * cold_top + 0.2 * glm_boost).clamp(0.0, 1.0);
    }

    // Experimental hail proxy (NOT radar-confirmed): high CAPE * shear * favorable freezing level
    let fzl_factor = ((4800.0 - x.freezing_level_m) / 1800.0).clamp(0.1, 1.0);
    let hail_proxy = (cape_term * shear_term * fzl_factor * storm_prob).clamp(0.0, 1.0);

    // Urban flash flood ("raudal") risk: heavy rain prob * antecedent saturation * urban basin weight
    let sat_factor = (0.35 + 0.65 * (x.antecedent_rain_24h_mm / 60.0).clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let basin = (0.30 + 0.70 * x.urban_basin_weight.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let flash_flood_risk = (x.ens_rain_15mm * sat_factor * basin).clamp(0.0, 1.0);

    let wind_gust_prob = x.ens_gust_70kmh.clamp(0.0, 1.0);

    HazardCell {
        rain_prob,
        storm_prob,
        hail_proxy,
        flash_flood_risk,
        wind_gust_prob,
    }
}

/// Wake-low surface pressure tendency check (from 2026-12-08 case diagnosis).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StationPressureObs {
    pub station_id: String,
    pub lat: f64,
    pub lon: f64,
    pub delta_p_hpa_per_h: f64,
    pub amplitude_hpa: f64,
}

fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0_f64;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().asin()
}

pub fn detect_wake_low(stations: &[StationPressureObs]) -> bool {
    let flagged: Vec<&StationPressureObs> = stations
        .iter()
        .filter(|s| s.delta_p_hpa_per_h <= -3.0 && s.amplitude_hpa >= 8.0)
        .collect();
    for i in 0..flagged.len() {
        for j in (i + 1)..flagged.len() {
            if haversine_km(flagged[i].lat, flagged[i].lon, flagged[j].lat, flagged[j].lon) <= 150.0 {
                return true;
            }
        }
    }
    false
}

/// GOES-19 ABI Fixed Grid (radians x, y) -> geographic (lat, lon in degrees).
/// Standard GOES-R PUG-L2+ projection constants (GRS80 ellipsoid, lon_0 = -75.2 deg).
pub fn goes_fixed_grid_to_latlon(x_rad: f64, y_rad: f64, lon_origin_deg: f64) -> Option<(f64, f64)> {
    const R_EQ: f64 = 6_378_137.0;
    const R_POL: f64 = 6_356_752.31414;
    const H: f64 = 42_164_160.0;
    const E2: f64 = 1.0 - (R_POL * R_POL) / (R_EQ * R_EQ);

    let sin_x = x_rad.sin();
    let cos_x = x_rad.cos();
    let sin_y = y_rad.sin();
    let cos_y = y_rad.cos();

    let a = sin_x * sin_x + cos_x * cos_x * (cos_y * cos_y + (R_EQ * R_EQ) / (R_POL * R_POL) * sin_y * sin_y);
    let b = -2.0 * H * cos_x * cos_y;
    let c = H * H - R_EQ * R_EQ;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return None;
    }

    let r_s = (-b - disc.sqrt()) / (2.0 * a);
    let s_x = r_s * cos_x * cos_y;
    let s_y = -r_s * sin_x;
    let s_z = r_s * cos_x * sin_y;

    let lat = ((R_EQ * R_EQ) / (R_POL * R_POL) * (s_z / ((H - s_x).hypot(s_y)))).atan().to_degrees();
    let lon = lon_origin_deg - (s_y.atan2(H - s_x)).to_degrees();
    let _ = E2;
    Some((lat, lon))
}

/// Point-in-polygon helper shared between server and `clima-wasm`.
pub fn point_in_polygon(lon: f64, lat: f64, ring: &[(f64, f64)]) -> bool {
    if ring.len() < 3 {
        return false;
    }
    let coords: Vec<Coord<f64>> = ring.iter().map(|&(x, y)| Coord { x, y }).collect();
    let poly = Polygon::new(LineString::from(coords), vec![]);
    poly.contains(&Coord { x: lon, y: lat })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GridSpec {
    pub bbox: [f64; 4],
    pub nx: usize,
    pub ny: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HourlyFrame {
    pub rain: Vec<u8>,
    pub storm: Vec<u8>,
    pub wind_gust: Vec<u8>,
    pub hail_proxy: Vec<u8>,
    pub flash_flood: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rain_mmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gust_kmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sallj_kmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qnh_hpa: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cape_jkg: Option<Vec<i32>>,
    #[serde(default)]
    pub polygons: Vec<serde_json::Value>,
}

fn rot_gauss(lon: f64, lat: f64, cx: f64, cy: f64, sx: f64, sy: f64, angle_deg: f64) -> f64 {
    let th = angle_deg.to_radians();
    let dx = lon - cx;
    let dy = lat - cy;
    let rx = dx * th.cos() + dy * th.sin();
    let ry = -dx * th.sin() + dy * th.cos();
    (-0.5 * ((rx / sx).powi(2) + (ry / sy).powi(2))).exp()
}

/// Compute continuous South America + Paraguay hourly grid frame in pure Rust.
pub fn compute_hourly_frame(spec: &GridSpec, hour: u32) -> HourlyFrame {
    let [w, s, e, n] = spec.bbox;
    let dlon = (e - w) / (spec.nx - 1) as f64;
    let dlat = (n - s) / (spec.ny - 1) as f64;
    let h = hour as f64;
    let total = spec.nx * spec.ny;

    let mut rain = Vec::with_capacity(total);
    let mut storm = Vec::with_capacity(total);
    let mut wind_gust = Vec::with_capacity(total);
    let mut hail_proxy = Vec::with_capacity(total);
    let mut flash_flood = Vec::with_capacity(total);

    let urban_centers = [
        (-57.58_f64, -25.30_f64, 1.0_f64, 1.4_f64),
        (-54.61, -25.51, 0.85, 1.1),
        (-55.86, -27.33, 0.80, 1.0),
        (-58.38, -34.60, 0.85, 1.8),
        (-46.63, -23.55, 0.85, 1.8),
        (-51.23, -30.03, 0.80, 1.5),
    ];

    for iy in 0..spec.ny {
        let lat = n - (iy as f64) * dlat;
        for ix in 0..spec.nx {
            let lon = w + (ix as f64) * dlon;

            let mcs_band = rot_gauss(lon, lat, -58.4 + 0.24 * h, -26.4 + 0.17 * h, 5.8, 2.1, 32.0);
            let mcs_core = rot_gauss(lon, lat, -57.8 + 0.20 * h, -25.8 + 0.14 * h, 2.6, 1.6, 25.0);
            let front_tail = 0.72 * rot_gauss(lon, lat, -55.5 + 0.28 * h, -32.2 + 0.12 * h, 7.5, 2.2, -22.0);
            let sacz = 0.78 * rot_gauss(lon, lat, -53.0 + 0.08 * h, -15.5 + 0.04 * h, 11.0, 4.2, -35.0);
            let amazon = 0.72 * rot_gauss(lon, lat, -66.5, -4.5 + 0.05 * (h * 0.3).sin(), 10.5, 6.0, 10.0);
            let andes_nw = 0.58 * rot_gauss(lon, lat, -65.5 + 0.05 * h, -21.5, 3.2, 5.5, 8.0);
            let patagonia = 0.65 * rot_gauss(lon, lat, -71.0 + 0.45 * h, -44.5, 4.8, 6.5, 15.0);

            let tex = 0.92 + 0.08 * (lon * 0.9 + h * 0.25).sin() * (lat * 1.1 - h * 0.15).cos();
            let synoptic = (mcs_band.max(mcs_core).max(front_tail).max(sacz).max(amazon).max(andes_nw).max(patagonia) * tex).clamp(0.0, 1.0);
            let intense = (mcs_core.max(0.85 * mcs_band).max(0.70 * sacz).max(0.55 * front_tail) * tex).clamp(0.0, 1.0);

            let ens_rain_1mm = (0.95 * synoptic).clamp(0.0, 1.0);
            let ens_rain_15mm = (0.84 * intense.powf(1.25)).clamp(0.0, 1.0);
            let mucape = 2400.0 * mcs_core.max(0.85 * mcs_band).max(0.65 * sacz).max(0.55 * amazon);
            let shear = 22.0 * mcs_core.max(0.80 * mcs_band).max(0.60 * front_tail) + 5.0;

            let mut urban_w = 0.22_f64;
            for &(ux, uy, w_val, rad) in &urban_centers {
                let d = (lon - ux).hypot(lat - uy);
                urban_w = urban_w.max(w_val * (-(d / rad).powi(2)).exp());
            }

            let wind_prob = (0.88 * mcs_core).max(0.72 * mcs_band).max(0.62 * front_tail).max(0.58 * patagonia) * tex;
            let haz = compute_hazard_cell(CellInputs {
                ens_rain_1mm: ens_rain_1mm as f32,
                ens_rain_15mm: ens_rain_15mm as f32,
                mucape_j_kg: mucape as f32,
                shear_0_6km_ms: shear as f32,
                freezing_level_m: (3600.0 + (lat + 26.0).abs() * 60.0) as f32,
                antecedent_rain_24h_mm: (35.0 * intense) as f32,
                urban_basin_weight: urban_w as f32,
                ens_gust_70kmh: wind_prob.clamp(0.0, 1.0) as f32,
                goes_bt_k: if hour <= 2 && mcs_core > 0.45 { Some(202.0) } else { None },
                glm_flashes: if hour <= 2 && mcs_core > 0.45 { Some((11.0 * mcs_core) as f32) } else { None },
            });

            rain.push((haz.rain_prob * 100.0).round() as u8);
            storm.push((haz.storm_prob * 100.0).round() as u8);
            wind_gust.push((haz.wind_gust_prob * 100.0).round() as u8);
            hail_proxy.push((haz.hail_proxy * 100.0).round() as u8);
            flash_flood.push((haz.flash_flood_risk * 100.0).round() as u8);
        }
    }

    HourlyFrame {
        rain,
        storm,
        wind_gust,
        hail_proxy,
        flash_flood,
        rain_mmh: None,
        gust_kmh: None,
        sallj_kmh: None,
        qnh_hpa: None,
        cape_jkg: None,
        polygons: Vec::new(),
    }
}

/// User notification preferences (privacy-safe: department/cell only, never raw GPS).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertPreferences {
    pub dept_id: String,
    pub min_wind_pct: u8,
    pub min_rain_pct: u8,
    pub min_raudal_pct: u8,
    pub quiet_start_h: u8,
    pub quiet_end_h: u8,
    pub max_per_day: u8,
}

impl Default for AlertPreferences {
    fn default() -> Self {
        Self {
            dept_id: "CEN".into(),
            min_wind_pct: 70,
            min_rain_pct: 75,
            min_raudal_pct: 60,
            quiet_start_h: 23,
            quiet_end_h: 6,
            max_per_day: 4,
        }
    }
}

/// Actionable 3-line CAP-style notification preview (always `shadow_only` in Phase 0/1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapAlertPreview {
    pub level: String, // "amarillo" | "naranja" | "rojo" | "ninguno"
    pub phenomenon: String,
    pub department: String,
    pub eta_window: String,
    pub action_text: String,
    pub headline: String,
    pub disclaimer: &'static str,
    pub shadow_only: bool,
    pub would_dispatch: bool,
    pub suppressed_reason: Option<String>,
}

fn is_quiet_hour(local_hour: u8, start: u8, end: u8) -> bool {
    if start == end {
        return false;
    }
    if start < end {
        local_hour >= start && local_hour < end
    } else {
        local_hour >= start || local_hour < end
    }
}

/// Evaluate anti-fatigue notification rules (thresholds, quiet hours, hysteresis, daily cap).
pub fn evaluate_alert_rules(
    dept_name: &str,
    wind_pct: u8,
    rain_pct: u8,
    raudal_pct: u8,
    eta_window: &str,
    local_hour: u8,
    sent_today: u8,
    mins_since_last: u32,
    prefs: &AlertPreferences,
) -> CapAlertPreview {
    let mut best_phenom = "Sin amenaza significativa";
    let mut best_val = 0u8;
    let mut action = "Monitoreo normal.";

    if wind_pct >= prefs.min_wind_pct && wind_pct >= best_val {
        best_val = wind_pct;
        best_phenom = "Viento / Wake Low";
        action = "Asegurá objetos sueltos y evitá zonas arboladas.";
    }
    if raudal_pct >= prefs.min_raudal_pct && raudal_pct > best_val {
        best_val = raudal_pct;
        best_phenom = "Riesgo de Raudal";
        action = "Evitá cruces de arroyos y calles anegables.";
    }
    if rain_pct >= prefs.min_rain_pct && rain_pct > best_val {
        best_val = rain_pct;
        best_phenom = "Lluvia Intensa / Tormenta";
        action = "Buscá resguardo seguro y desconectá equipos sensibles.";
    }

    if best_val == 0 {
        return CapAlertPreview {
            level: "ninguno".into(),
            phenomenon: best_phenom.into(),
            department: dept_name.into(),
            eta_window: eta_window.into(),
            action_text: action.into(),
            headline: format!("Sin alertas sobre tus umbrales en {dept_name}"),
            disclaimer: "NO OFICIAL DMH-DINAC · SHADOW MODE",
            shadow_only: true,
            would_dispatch: false,
            suppressed_reason: Some("Debajo de tus umbrales configurados".into()),
        };
    }

    let level = if best_val >= 85 {
        "rojo"
    } else if best_val >= 70 {
        "naranja"
    } else {
        "amarillo"
    };

    let mut suppressed: Option<String> = None;
    if level != "rojo" && sent_today >= prefs.max_per_day {
        suppressed = Some(format!("Tope diario alcanzado ({}/{})", sent_today, prefs.max_per_day));
    } else if level != "rojo" && mins_since_last < 20 {
        suppressed = Some(format!("Histéresis activa ({mins_since_last} min < 20 min)"));
    } else if level == "amarillo" && is_quiet_hour(local_hour, prefs.quiet_start_h, prefs.quiet_end_h) {
        suppressed = Some("Silenciado por horario nocturno (solo Naranja/Rojo despiertan)".into());
    }

    let badge = match level {
        "rojo" => "🔴 ALERTA ROJA",
        "naranja" => "🟠 ALERTA NARANJA",
        _ => "🟡 ALERTA AMARILLA",
    };

    CapAlertPreview {
        level: level.into(),
        phenomenon: best_phenom.into(),
        department: dept_name.into(),
        eta_window: eta_window.into(),
        action_text: action.into(),
        headline: format!("{badge} · {best_phenom} en {dept_name}"),
        disclaimer: "NO OFICIAL DMH-DINAC · SHADOW MODE",
        shadow_only: true,
        would_dispatch: suppressed.is_none(),
        suppressed_reason: suppressed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wake_low_requires_two_stations() {
        let one = vec![StationPressureObs {
            station_id: "SGAS".into(),
            lat: -25.24,
            lon: -57.52,
            delta_p_hpa_per_h: -11.79,
            amplitude_hpa: 12.0,
        }];
        assert!(!detect_wake_low(&one));

        // Far station (> 150 km) should NOT trigger wake-low
        let far = vec![
            one[0].clone(),
            StationPressureObs {
                station_id: "BOQ".into(),
                lat: -21.0,
                lon: -61.0,
                delta_p_hpa_per_h: -5.0,
                amplitude_hpa: 10.0,
            },
        ];
        assert!(!detect_wake_low(&far));

        // Nearby station (< 150 km) triggers wake-low
        let two = vec![
            one[0].clone(),
            StationPressureObs {
                station_id: "OMBG".into(),
                lat: -25.33,
                lon: -57.51,
                delta_p_hpa_per_h: -4.2,
                amplitude_hpa: 9.0,
            },
        ];
        assert!(detect_wake_low(&two));
    }

    #[test]
    fn test_goes_nadir_projection() {
        let (lat, lon) = goes_fixed_grid_to_latlon(0.0, 0.0, -75.2).unwrap();
        assert!(lat.abs() < 1e-6);
        assert!((lon - (-75.2)).abs() < 1e-6);
    }

    #[test]
    fn test_hazard_cell_bounds() {
        let h = compute_hazard_cell(CellInputs {
            ens_rain_1mm: 0.85,
            ens_rain_15mm: 0.60,
            mucape_j_kg: 2400.0,
            shear_0_6km_ms: 22.0,
            freezing_level_m: 3800.0,
            antecedent_rain_24h_mm: 45.0,
            urban_basin_weight: 0.9,
            ens_gust_70kmh: 0.55,
            goes_bt_k: Some(205.0),
            glm_flashes: Some(12.0),
        });
        assert!(h.storm_prob > 0.8);
        assert!(h.hail_proxy > 0.4);
        assert!(h.flash_flood_risk > 0.4);
    }

    #[test]
    fn test_alert_anti_fatigue_and_quiet_hours() {
        let prefs = AlertPreferences::default();
        // Amarillo at 02:00 local -> suppressed by quiet hours
        let q = evaluate_alert_rules("Central", 65, 76, 40, "02:00–03:00", 2, 0, 60, &prefs);
        assert_eq!(q.level, "naranja"); // rain 76% -> naranja wakes up
        assert!(q.would_dispatch);

        let y = evaluate_alert_rules(
            "Central",
            65,
            65,
            62,
            "02:00–03:00",
            2,
            0,
            60,
            &AlertPreferences {
                min_raudal_pct: 60,
                ..prefs.clone()
            },
        );
        assert_eq!(y.level, "amarillo");
        assert!(!y.would_dispatch);
        assert!(y.suppressed_reason.is_some());

        // Hysteresis (< 20 min) suppresses non-rojo
        let hyst = evaluate_alert_rules("Central", 75, 40, 20, "18:00–19:00", 18, 1, 10, &prefs);
        assert!(!hyst.would_dispatch);
    }
}
