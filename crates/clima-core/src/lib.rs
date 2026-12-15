//! Pure-Rust meteorological domain types, GOES-19 Fixed Grid projection,
//! wake-low pressure tendency detector, and hourly hazard proxies.

use geo::{Contains, Coord, LineString, Polygon};
use serde::{Deserialize, Serialize};

/// Wake-low detector thresholds. These mirror `docs/SAP.md` section 4 (Layer C)
/// and `docs/MECHANISM_2026-12-08.md`; keep them in one place so the API and the
/// documentation cannot drift apart again.
pub const WAKE_LOW_DELTA_P_HPA_H: f64 = -3.0;
pub const WAKE_LOW_AMPLITUDE_HPA: f64 = 8.0;
pub const WAKE_LOW_RADIUS_KM: f64 = 60.0;
pub const WAKE_LOW_WIND_VEER_DEG: f64 = 30.0;
/// Below this fraction of the expected pressure network the detector must say
/// `insufficient_data`, never "no alert" (SAP section 3.1).
pub const PRESSURE_NETWORK_MIN_FRACTION: f64 = 0.70;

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

    /// National Paraguay grid with a small buffer: all 17 departments plus
    /// Asunción. The operational `py_grid` uses this bbox at 165×165 (~6 km).
    pub const PARAGUAY_NATIONAL: Self = Self {
        west: -63.5,
        south: -28.5,
        east: -53.5,
        north: -19.0,
    };

    /// Backwards-compatible alias for the national coverage box.
    pub const PARAGUAY_FOCUS: Self = Self::PARAGUAY_NATIONAL;
}

/// Operational national grid size. GFS/GEFS remain ~25 km; this is the
/// display/assimilation grid, not the effective NWP resolution.
pub const PARAGUAY_GRID_NX: usize = 165;
pub const PARAGUAY_GRID_NY: usize = 165;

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
    /// Convective inhibition (J/kg, positive magnitude)
    pub cin_j_kg: f32,
    /// 0-6 km bulk wind shear (m/s)
    pub shear_0_6km_ms: f32,
    /// Freezing level height (m AGL); used as a WBZ proxy
    pub freezing_level_m: f32,
    /// 700-500 hPa lapse rate (C/km)
    pub lapse_700_500_c_km: f32,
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
    /// GOES-19 BTD(C08 - C13) in kelvin (water vapour minus IR window).
    /// Missing data is encoded as `0.0`; negative values never penalise.
    pub btd_c08_c13_k: f32,
    /// GOES-19 BTD(C13 - C15) in kelvin (split-window difference). It feeds a
    /// small, bounded multiplier on the experimental hail proxy only; it is a
    /// split-window microphysics hint, never a hail retrieval. Missing data is
    /// encoded as `0.0` and is neutral.
    pub btd_c13_c15_k: f32,
    /// GOES-19 cloud-top cooling rate dBT/dt in K min^-1. Negative values mean
    /// the cloud top is cooling; missing data is encoded as `0.0`.
    pub cooling_k_per_min: f32,
}

/// Replace a non-finite diagnostic with its neutral value so a corrupt
/// satellite grid cannot poison the hazard probability with `NaN`.
fn finite_or(value: f32, neutral: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        neutral
    }
}

/// Inputs for the urban flash-flood ("raudal") proxy.
#[derive(Debug, Clone, Copy)]
pub struct RaudalInputs {
    /// Ensemble fraction with rain >= 15 mm/h (0..1).
    pub ens_rain_15mm: f32,
    /// Ensemble fraction with rain >= 30 mm/h (0..1). It is a subset of
    /// `ens_rain_15mm`; it adds a bounded intensity bonus, never replaces it.
    pub ens_rain_30mm: f32,
    /// Antecedent wetness equivalent (0-60 mm), from soil moisture or an
    /// observed rain archive.
    pub antecedent_rain_24h_mm: f32,
    /// Static urban-basin susceptibility weight (0..1).
    pub urban_basin_weight: f32,
    /// WRF-SMN 4 km rain rate at the matching lead (mm/h). Missing data is
    /// encoded as `0.0`; it adds at most +20%.
    pub wrf_rain_mmh: f32,
}

/// Compute the raudal index. The 0.60 dry-soil floor is deliberate: an
/// impervious urban basin can flood after an intense burst even when the
/// preceding soils are dry. `P30` adds at most +20% to account for members
/// that exceed the higher 30 mm/h threshold. This is an uncalibrated index,
/// not a probability.
pub fn compute_raudal_risk(x: RaudalInputs) -> f32 {
    let p15 = x.ens_rain_15mm.clamp(0.0, 1.0);
    // P30 is a subset of P15 by definition. Clamp it so a producer that swaps
    // fields cannot create an impossible >100% risk.
    let p30 = x.ens_rain_30mm.clamp(0.0, p15);
    let p30_bonus = 1.0 + 0.20 * p30;
    let wrf_bonus = 1.0 + 0.20 * (x.wrf_rain_mmh / 30.0).clamp(0.0, 1.0);
    let sat_factor =
        (0.60 + 0.40 * (x.antecedent_rain_24h_mm / 60.0).clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let basin = (0.30 + 0.70 * x.urban_basin_weight.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    (p15 * p30_bonus * wrf_bonus * sat_factor * basin).clamp(0.0, 1.0)
}

/// Compute hourly hazard probabilities and experimental proxies (no radar).
pub fn compute_hazard_cell(x: CellInputs) -> HazardCell {
    // The public "heavy rain" hazard is P(rain >= 15 mm/h), not P(rain >= 1 mm/h).
    // A 97% chance of >= 1 mm/h is common light rain and must never drive a
    // torrential-rain warning. The >= 1 mm/h fraction remains available as a
    // separate diagnostic (`rain_any`) in HourlyFrame.
    let rain_prob = x.ens_rain_15mm.clamp(0.0, 1.0);

    // Storm probability combines CAPE/shear environment with live GOES/GLM if present.
    // CIN is a suppressor: high CAPE under a strong cap is not a trigger.
    let cin_penalty = 1.0 - 0.60 * (x.cin_j_kg / 200.0).clamp(0.0, 1.0);
    let cape_term = (x.mucape_j_kg / 2500.0).clamp(0.0, 1.0) * cin_penalty;
    let shear_term = (x.shear_0_6km_ms / 20.0).clamp(0.0, 1.0);
    let mut storm_prob =
        (0.55 * cape_term + 0.25 * shear_term + 0.20 * x.ens_rain_1mm).clamp(0.0, 1.0);

    if let (Some(bt_k), Some(flashes)) = (x.goes_bt_k, x.glm_flashes) {
        let cold_top = ((240.0 - bt_k) / 40.0).clamp(0.0, 1.0); // < 213 K (-60 C) boosts
        let glm_boost = (flashes / 10.0).clamp(0.0, 1.0);
        // Only renormalise when there is actual cold-top or lightning evidence.
        // A warm clear-sky pixel with zero flashes must not halve the base storm
        // probability just because the GOES grid exists.
        if cold_top > 0.05 || glm_boost > 0.05 {
            storm_prob = (0.5 * storm_prob + 0.3 * cold_top + 0.2 * glm_boost).clamp(0.0, 1.0);
        }
    }

    // GOES-19 satellite evidence (documented in docs/GOES_PRODUCTS.md):
    //   * BTD(C08 - C13) >= 10 K means dry mid-level air over a cold IR top,
    //     an overshooting-top / severe-updraft signature. Only positive values
    //     count; the common negative BTD is treated as no evidence.
    //   * A cloud top cooling faster than 5 K/min is a rapid-intensification
    //     signature; only negative cooling rates (cooling) count.
    // Both terms are bounded [0, 1] and missing data is 0.0, so a cell without
    // satellite data keeps its base probability exactly.
    let btd_wv_ir = (finite_or(x.btd_c08_c13_k, 0.0) / 10.0).clamp(0.0, 1.0);
    let cooling_term = ((-finite_or(x.cooling_k_per_min, 0.0)) / 5.0).clamp(0.0, 1.0);
    // Renormalise the existing evidence: the base weights (0.55 CAPE, 0.25
    // shear, 0.20 ensemble rain, plus the optional GOES/GLM branch above) are
    // scaled by (1 - w_sat) and the satellite terms fill the remaining
    // probability mass. This adds small weights (0.10 BTD + 0.10 cooling),
    // never duplicates CAPE, and is strictly non-decreasing in both terms.
    let w_sat = (0.10 * btd_wv_ir + 0.10 * cooling_term).clamp(0.0, 0.20);
    let storm_prob = (storm_prob * (1.0 - w_sat) + w_sat).clamp(0.0, 1.0);

    // Experimental hail proxy (NOT radar-confirmed): MUCAPE * 0-6 km shear *
    // 700-500 hPa lapse rate * favorable WBZ/freezing level.
    let fzl_factor = ((4800.0 - x.freezing_level_m) / 1800.0).clamp(0.1, 1.0);
    let lapse_term = ((x.lapse_700_500_c_km - 4.0) / 5.0).clamp(0.0, 1.0);
    // Rapid cloud-top cooling also nudges the hail proxy up (small boost,
    // never above 1). Zero cooling leaves the proxy unchanged.
    // Split-window BTD(C13 - C15): a wide split-window difference is a weak
    // cloud-top microphysics hint (particle phase/size contrast) seen in deep
    // convection. This is a bounded multiplier, NOT a hail retrieval: only
    // |BTD| counts, it saturates at 10 K, and it adds at most +10 %. Zero or
    // non-finite input leaves the proxy exactly unchanged, so a cell without
    // split-window data keeps its previous value (the field is never "dead").
    let sw_term = (finite_or(x.btd_c13_c15_k, 0.0).abs() / 10.0).clamp(0.0, 1.0);
    let hail_proxy = (cape_term
        * shear_term
        * (0.5 + 0.5 * lapse_term)
        * fzl_factor
        * storm_prob
        * 1.1
        * (1.0 + 0.10 * cooling_term)
        * (1.0 + 0.10 * sw_term))
        .clamp(0.0, 1.0);

    // Urban flash flood ("raudal") risk. `CellInputs` has no P30 field (the
    // generic engine is used by the demo/tests), so P30 is 0 here; the live
    // server calls `compute_raudal_risk` with the GEFS P30 fraction.
    let flash_flood_risk = compute_raudal_risk(RaudalInputs {
        ens_rain_15mm: x.ens_rain_15mm,
        ens_rain_30mm: 0.0,
        antecedent_rain_24h_mm: x.antecedent_rain_24h_mm,
        urban_basin_weight: x.urban_basin_weight,
        wrf_rain_mmh: 0.0,
    });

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
///
/// `wind_veer_deg` is the absolute wind-direction change over the last hour.
/// `cold_cloud_top` is the GOES-19 cloud-shield test (`T_B <= -60 C`). `None`
/// means "satellite not available" and is treated as neutral, never as a
/// positive trigger.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StationPressureObs {
    pub station_id: String,
    pub lat: f64,
    pub lon: f64,
    pub delta_p_hpa_per_h: f64,
    pub amplitude_hpa: f64,
    #[serde(default)]
    pub wind_veer_deg: Option<f64>,
    #[serde(default)]
    pub cold_cloud_top: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeLowStatus {
    Detected,
    NotDetected,
    InsufficientData,
}

impl WakeLowStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Detected => "detected",
            Self::NotDetected => "not_detected",
            Self::InsufficientData => "insufficient_data",
        }
    }

    pub fn triggered(self) -> bool {
        matches!(self, Self::Detected)
    }
}

fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0_f64;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().asin()
}

/// Detect a wake low with the SAP Layer-C criteria.
///
/// `expected_stations` is the historical size of the pressure network. If the
/// active network is below `PRESSURE_NETWORK_MIN_FRACTION` of that value the
/// result is [`WakeLowStatus::InsufficientData`], not "no alert".
pub fn detect_wake_low(stations: &[StationPressureObs], expected_stations: usize) -> WakeLowStatus {
    let active = stations
        .iter()
        .filter(|s| s.delta_p_hpa_per_h.is_finite())
        .count();
    let expected = expected_stations.max(active);
    if active < 2
        || (expected > 0 && (active as f64) / (expected as f64) < PRESSURE_NETWORK_MIN_FRACTION)
    {
        return WakeLowStatus::InsufficientData;
    }

    let flagged: Vec<&StationPressureObs> = stations
        .iter()
        .filter(|s| {
            s.delta_p_hpa_per_h <= WAKE_LOW_DELTA_P_HPA_H
                && s.amplitude_hpa >= WAKE_LOW_AMPLITUDE_HPA
                && s.wind_veer_deg
                    .map(|v| v.abs() >= WAKE_LOW_WIND_VEER_DEG)
                    .unwrap_or(false)
                && s.cold_cloud_top.unwrap_or(true)
        })
        .collect();

    for i in 0..flagged.len() {
        for j in (i + 1)..flagged.len() {
            if haversine_km(
                flagged[i].lat,
                flagged[i].lon,
                flagged[j].lat,
                flagged[j].lon,
            ) <= WAKE_LOW_RADIUS_KM
            {
                return WakeLowStatus::Detected;
            }
        }
    }
    WakeLowStatus::NotDetected
}

/// GOES-19 ABI Fixed Grid (radians x, y) -> geographic (lat, lon in degrees).
/// Standard GOES-R PUG-L2+ projection constants (GRS80 ellipsoid, lon_0 = -75.2 deg).
pub fn goes_fixed_grid_to_latlon(
    x_rad: f64,
    y_rad: f64,
    lon_origin_deg: f64,
) -> Option<(f64, f64)> {
    const R_EQ: f64 = 6_378_137.0;
    const R_POL: f64 = 6_356_752.314_14;
    const H: f64 = 42_164_160.0;

    let sin_x = x_rad.sin();
    let cos_x = x_rad.cos();
    let sin_y = y_rad.sin();
    let cos_y = y_rad.cos();

    let a = sin_x * sin_x
        + cos_x * cos_x * (cos_y * cos_y + (R_EQ * R_EQ) / (R_POL * R_POL) * sin_y * sin_y);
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

    let lat = ((R_EQ * R_EQ) / (R_POL * R_POL) * (s_z / ((H - s_x).hypot(s_y))))
        .atan()
        .to_degrees();
    let lon = lon_origin_deg - (s_y.atan2(H - s_x)).to_degrees();
    Some((lat, lon))
}

/// Correct the apparent (surface-intersection) position of a cloud top for
/// geostationary parallax.
///
/// `lat_app`/`lon_app` are the geodetic coordinates returned by
/// [`goes_fixed_grid_to_latlon`] for the *surface* intersection of the ABI
/// line of sight. `cloud_top_m` is the cloud-top height above the ellipsoid
/// (AGL is a good approximation for the ~10-16 km tops that matter here).
/// The returned coordinates are the true sub-cloud geodetic position.
///
/// The cloud is the intersection of the same satellite ray with the ellipsoid
/// inflated by `cloud_top_m`; its geodetic latitude/longitude are also the
/// coordinates of the surface point below it. This is the operational
/// moist-adiabat / thermal-profile method used by Kotarba (2026, AMT).
pub fn parallax_correct(
    lat_app: f64,
    lon_app: f64,
    cloud_top_m: f64,
    lon_origin_deg: f64,
) -> (f64, f64) {
    const R_EQ: f64 = 6_378_137.0;
    const R_POL: f64 = 6_356_752.314_14;
    const H: f64 = 42_164_160.0;
    const E2: f64 = 1.0 - (R_POL * R_POL) / (R_EQ * R_EQ);

    if !cloud_top_m.is_finite() || cloud_top_m <= 0.0 {
        return (lat_app, lon_app);
    }

    let lat = lat_app.to_radians();
    let dlon = (lon_app - lon_origin_deg).to_radians();
    let n = R_EQ / (1.0 - E2 * lat.sin().powi(2)).sqrt();
    let p0 = [
        n * lat.cos() * dlon.cos(),
        n * lat.cos() * dlon.sin(),
        n * (1.0 - E2) * lat.sin(),
    ];
    let s = [H, 0.0, 0.0];
    let d = [p0[0] - s[0], p0[1] - s[1], p0[2] - s[2]];

    let a_z = R_EQ + cloud_top_m;
    let b_z = R_POL + cloud_top_m;
    let qa = d[0] * d[0] / (a_z * a_z) + d[1] * d[1] / (a_z * a_z) + d[2] * d[2] / (b_z * b_z);
    let qb =
        2.0 * (s[0] * d[0] / (a_z * a_z) + s[1] * d[1] / (a_z * a_z) + s[2] * d[2] / (b_z * b_z));
    let qc =
        s[0] * s[0] / (a_z * a_z) + s[1] * s[1] / (a_z * a_z) + s[2] * s[2] / (b_z * b_z) - 1.0;

    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return (lat_app, lon_app);
    }
    let sqrt_disc = disc.sqrt();
    let t1 = (-qb - sqrt_disc) / (2.0 * qa);
    let t2 = (-qb + sqrt_disc) / (2.0 * qa);
    let t = if t1 > 0.0 && t1 < 1.0 {
        t1
    } else if t2 > 0.0 && t2 < 1.0 {
        t2
    } else {
        return (lat_app, lon_app);
    };

    let c = [s[0] + t * d[0], s[1] + t * d[1], s[2] + t * d[2]];
    let p = (c[0] * c[0] + c[1] * c[1]).sqrt();
    if p <= f64::EPSILON {
        return (0.0, lon_origin_deg);
    }

    // Bowring's closed-form ECEF -> geodetic conversion.
    let ep2 = (R_EQ * R_EQ - R_POL * R_POL) / (R_POL * R_POL);
    let theta = (c[2] * R_EQ).atan2(p * R_POL);
    let lat_corr = (c[2] + ep2 * R_POL * theta.sin().powi(3))
        .atan2(p - E2 * R_EQ * theta.cos().powi(3))
        .to_degrees();
    let lon_corr = (lon_origin_deg + c[1].atan2(c[0]).to_degrees() + 540.0) % 360.0 - 180.0;
    (lat_corr, lon_corr)
}

/// Corfidi downshear motion vector (reference implementation for the Phase-2
/// Rust port; `scripts/nowcast_motion.R` is the numerical oracle).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MotionVector {
    pub u_ms: f64,
    pub v_ms: f64,
    pub speed_kmh: f64,
    pub dir_to_deg: Option<f64>,
}

pub fn corfidi_downshear(u850: f64, v850: f64, u_mean: f64, v_mean: f64) -> MotionVector {
    let prop_u = u_mean - u850;
    let prop_v = v_mean - v850;
    let u = u_mean + prop_u;
    let v = v_mean + prop_v;
    let speed = u.hypot(v) * 3.6;
    let dir = if speed > 1e-9 {
        Some((u.atan2(v).to_degrees() + 360.0) % 360.0)
    } else {
        None
    };
    MotionVector {
        u_ms: u,
        v_ms: v,
        speed_kmh: speed,
        dir_to_deg: dir,
    }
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
    /// Heavy-rain hazard index [0..100]. With GEFS this is P(rain >= 15 mm/h);
    /// the deterministic GFS fallback is a normalized intensity proxy.
    pub rain: Vec<u8>,
    /// Any-rain probability [0..100]: GEFS P(rain >= 1 mm/h), kept separate
    /// from the heavy-rain hazard and never used as a torrential-rain trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rain_any: Option<Vec<u8>>,
    /// Torrential-rain probability [0..100]: GEFS P(rain >= 30 mm/h). This is
    /// the ensemble input for R1-style alerts; `None` when not produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rain_torrential: Option<Vec<u8>>,
    /// Storm probability proxy [0..100] from CAPE/CIN/shear/rain (and GOES/GLM
    /// when present).
    pub storm: Vec<u8>,
    /// Gust hazard index [0..100]. With GEFS this is P(gust >= 70 km/h);
    /// the deterministic GFS fallback is a normalized gust proxy.
    pub wind_gust: Vec<u8>,
    /// Experimental hail proxy [0..100], not radar-confirmed.
    pub hail_proxy: Vec<u8>,
    /// Urban flash-flood ("raudal") risk [0..100].
    pub flash_flood: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rain_mmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gust_kmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sallj_kmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sallj_flag: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qnh_hpa: Option<Vec<f32>>,
    /// Most-unstable CAPE (J/kg). The historical JSON key is kept for
    /// compatibility with the web client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cape_jkg: Option<Vec<i32>>,
    /// Internal NWP physics: consumed by `compute_hazard_cell`, not sent to
    /// the public API (keeps the mobile payload small).
    #[serde(default, skip_serializing)]
    pub cin_jkg: Option<Vec<i32>>,
    #[serde(default, skip_serializing)]
    pub shear_0_6km_ms: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub freezing_level_m: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub lapse_700_500_c_km: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub pwat_mm: Option<Vec<f32>>,
    /// GFS top-layer (0-10 cm) volumetric soil moisture (m3 m-3), used as the
    /// antecedent-wetness input for the raudal proxy. `None` entries are
    /// masked/water cells and mean "no soil data", never dry soil. Internal
    /// only: it is consumed by `compute_hazard_cell`, not published in the
    /// mobile payload.
    #[serde(default, skip_serializing)]
    pub soil_moisture_0_10cm: Option<Vec<Option<f32>>>,
    #[serde(default, skip_serializing)]
    pub ens_rain_1mm: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub ens_rain_15mm: Option<Vec<f32>>,
    /// Ensemble fraction with rain >= 30 mm/h; a subset of `ens_rain_15mm`.
    #[serde(default, skip_serializing)]
    pub ens_rain_30mm: Option<Vec<f32>>,
    /// WRF-SMN 4 km rain rate (mm/h) at the matching lead. Internal only.
    #[serde(default, skip_serializing)]
    pub wrf_rain_mmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub ens_gust_70kmh: Option<Vec<f32>>,
    /// GEFS member fractions for severe/extreme gusts (km/h). Internal
    /// alert-evidence fields, not calibrated probabilities.
    #[serde(default, skip_serializing)]
    pub ens_gust_90kmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub ens_gust_110kmh: Option<Vec<f32>>,
    /// Optional Corfidi inputs/outputs from the GFS ingest (Phase 2).
    #[serde(default, skip_serializing)]
    pub u_mean_850_300: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub v_mean_850_300: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub u_mean_850_500: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub v_mean_850_500: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub corfidi_u: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub corfidi_v: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub corfidi_speed_kmh: Option<Vec<f32>>,
    #[serde(default, skip_serializing)]
    pub corfidi_dir_to_deg: Option<Vec<f32>>,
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

/// Static urban-basin susceptibility weight for the main La Plata cities.
/// Used by both the synthetic frame generator and the live NWP hazard pass.
pub fn urban_basin_weight(lon: f64, lat: f64) -> f64 {
    let urban_centers = [
        // Asunción metro: a broad, slightly lower background so the six known
        // raudal hotspots below stand out instead of being buried in a 1.4 deg
        // Gaussian.
        (-57.58_f64, -25.30_f64, 0.90_f64, 0.45_f64),
        (-54.61, -25.51, 0.85, 1.1),
        (-55.86, -27.33, 0.80, 1.0),
        (-58.38, -34.60, 0.85, 1.8),
        (-46.63, -23.55, 0.85, 1.8),
        (-51.23, -30.03, 0.80, 1.5),
    ];
    let mut w = 0.22_f64;
    for &(ux, uy, w_val, rad) in &urban_centers {
        let dx = (lon - ux) * lat.to_radians().cos();
        let dy = lat - uy;
        let d = dx.hypot(dy);
        w = w.max(w_val * (-(d / rad).powi(2)).exp());
    }
    w.max(raudal_hotspot_weight(lon, lat))
}

/// Expert hotspot anchors from the public map (`web/src/lib/geo.js`). They are
/// not a drainage/DEM model; they keep the six known Asunción crossings at full
/// susceptibility when a static built-up layer would otherwise lower them.
pub fn raudal_hotspot_weight(lon: f64, lat: f64) -> f64 {
    let hotspots = [
        (-57.602_f64, -25.286_f64),
        (-57.547, -25.276),
        (-57.575, -25.308),
        (-57.612, -25.271),
        (-57.624, -25.344),
        (-57.515, -25.341),
    ];
    let mut w = 0.0_f64;
    for &(ux, uy) in &hotspots {
        let dx = (lon - ux) * lat.to_radians().cos();
        let dy = lat - uy;
        let d = dx.hypot(dy);
        w = w.max((-(d / 0.10).powi(2)).exp());
    }
    w
}

/// Convert GFS top-layer (0-10 cm) volumetric soil moisture (m3 m-3) to a
/// 0-60 mm antecedent-wetness equivalent for the raudal proxy. The anchors
/// 0.10 -> 0 mm and 0.40 -> 60 mm are an explicit operational mapping, not a
/// water-balance calculation. Non-finite input is treated as "no data" (0 mm),
/// never as saturated soil.
pub fn soil_moisture_to_antecedent_mm(soilw: f32) -> f32 {
    if !soilw.is_finite() {
        return 0.0;
    }
    60.0 * ((soilw - 0.10) / 0.30).clamp(0.0, 1.0)
}

/// Compute continuous South America + Paraguay hourly grid frame in pure Rust.
pub fn compute_hourly_frame(spec: &GridSpec, hour: u32) -> HourlyFrame {
    let [w, s, e, n] = spec.bbox;
    let dlon = (e - w) / (spec.nx - 1) as f64;
    let dlat = (n - s) / (spec.ny - 1) as f64;
    let h = hour as f64;
    let total = spec.nx * spec.ny;

    let mut rain = Vec::with_capacity(total);
    let mut rain_any = Vec::with_capacity(total);
    let mut storm = Vec::with_capacity(total);
    let mut wind_gust = Vec::with_capacity(total);
    let mut hail_proxy = Vec::with_capacity(total);
    let mut flash_flood = Vec::with_capacity(total);

    for iy in 0..spec.ny {
        let lat = n - (iy as f64) * dlat;
        for ix in 0..spec.nx {
            let lon = w + (ix as f64) * dlon;

            let mcs_band = rot_gauss(lon, lat, -58.4 + 0.24 * h, -26.4 + 0.17 * h, 5.8, 2.1, 32.0);
            let mcs_core = rot_gauss(lon, lat, -57.8 + 0.20 * h, -25.8 + 0.14 * h, 2.6, 1.6, 25.0);
            let front_tail = 0.72
                * rot_gauss(
                    lon,
                    lat,
                    -55.5 + 0.28 * h,
                    -32.2 + 0.12 * h,
                    7.5,
                    2.2,
                    -22.0,
                );
            let sacz = 0.78
                * rot_gauss(
                    lon,
                    lat,
                    -53.0 + 0.08 * h,
                    -15.5 + 0.04 * h,
                    11.0,
                    4.2,
                    -35.0,
                );
            let amazon = 0.72
                * rot_gauss(
                    lon,
                    lat,
                    -66.5,
                    -4.5 + 0.05 * (h * 0.3).sin(),
                    10.5,
                    6.0,
                    10.0,
                );
            let andes_nw = 0.58 * rot_gauss(lon, lat, -65.5 + 0.05 * h, -21.5, 3.2, 5.5, 8.0);
            let patagonia = 0.65 * rot_gauss(lon, lat, -71.0 + 0.45 * h, -44.5, 4.8, 6.5, 15.0);

            let tex = 0.92 + 0.08 * (lon * 0.9 + h * 0.25).sin() * (lat * 1.1 - h * 0.15).cos();
            let synoptic = (mcs_band
                .max(mcs_core)
                .max(front_tail)
                .max(sacz)
                .max(amazon)
                .max(andes_nw)
                .max(patagonia)
                * tex)
                .clamp(0.0, 1.0);
            let intense = (mcs_core
                .max(0.85 * mcs_band)
                .max(0.70 * sacz)
                .max(0.55 * front_tail)
                * tex)
                .clamp(0.0, 1.0);

            let ens_rain_1mm = (0.95 * synoptic).clamp(0.0, 1.0);
            let ens_rain_15mm = (0.84 * intense.powf(1.25)).clamp(0.0, 1.0);
            let mucape = 2400.0
                * mcs_core
                    .max(0.85 * mcs_band)
                    .max(0.65 * sacz)
                    .max(0.55 * amazon);
            let shear = 22.0 * mcs_core.max(0.80 * mcs_band).max(0.60 * front_tail) + 5.0;

            let urban_w = urban_basin_weight(lon, lat);

            let wind_prob = (0.88 * mcs_core)
                .max(0.72 * mcs_band)
                .max(0.62 * front_tail)
                .max(0.58 * patagonia)
                * tex;
            let haz = compute_hazard_cell(CellInputs {
                ens_rain_1mm: ens_rain_1mm as f32,
                ens_rain_15mm: ens_rain_15mm as f32,
                mucape_j_kg: mucape as f32,
                cin_j_kg: 0.0,
                shear_0_6km_ms: shear as f32,
                freezing_level_m: (3600.0 + (lat + 26.0).abs() * 60.0) as f32,
                lapse_700_500_c_km: 6.5,
                antecedent_rain_24h_mm: (35.0 * intense) as f32,
                urban_basin_weight: urban_w as f32,
                ens_gust_70kmh: wind_prob.clamp(0.0, 1.0) as f32,
                goes_bt_k: if hour <= 2 && mcs_core > 0.45 {
                    Some(202.0)
                } else {
                    None
                },
                glm_flashes: if hour <= 2 && mcs_core > 0.45 {
                    Some((11.0 * mcs_core) as f32)
                } else {
                    None
                },
                // The synthetic demo generator does not carry GOES BTD or
                // cooling grids; neutral values keep the demo unchanged.
                btd_c08_c13_k: 0.0,
                btd_c13_c15_k: 0.0,
                cooling_k_per_min: 0.0,
            });

            rain.push((haz.rain_prob * 100.0).round() as u8);
            rain_any.push((ens_rain_1mm * 100.0).round() as u8);
            storm.push((haz.storm_prob * 100.0).round() as u8);
            wind_gust.push((haz.wind_gust_prob * 100.0).round() as u8);
            hail_proxy.push((haz.hail_proxy * 100.0).round() as u8);
            flash_flood.push((haz.flash_flood_risk * 100.0).round() as u8);
        }
    }

    HourlyFrame {
        rain,
        rain_any: Some(rain_any),
        rain_torrential: None,
        storm,
        wind_gust,
        hail_proxy,
        flash_flood,
        rain_mmh: None,
        gust_kmh: None,
        sallj_kmh: None,
        sallj_flag: None,
        qnh_hpa: None,
        cape_jkg: None,
        cin_jkg: None,
        shear_0_6km_ms: None,
        freezing_level_m: None,
        lapse_700_500_c_km: None,
        pwat_mm: None,
        soil_moisture_0_10cm: None,
        ens_rain_1mm: None,
        ens_rain_15mm: None,
        ens_rain_30mm: None,
        wrf_rain_mmh: None,
        ens_gust_70kmh: None,
        ens_gust_90kmh: None,
        ens_gust_110kmh: None,
        u_mean_850_300: None,
        v_mean_850_300: None,
        u_mean_850_500: None,
        v_mean_850_500: None,
        corfidi_u: None,
        corfidi_v: None,
        corfidi_speed_kmh: None,
        corfidi_dir_to_deg: None,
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

/// Meteorological severity layer (hazard), independent of the civil-protection action layer.
///
/// This is the "peligro" side of the two-layer model: it describes how unusual the
/// atmospheric signal is, not what a civil-protection agency should do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HazardSeverity {
    None,
    Minor,
    Moderate,
    Severe,
    Extreme,
}

impl HazardSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minor => "minor",
            Self::Moderate => "moderate",
            Self::Severe => "severe",
            Self::Extreme => "extreme",
        }
    }

    /// Five hazard classes from the 0-100 hazard proxy.
    pub fn from_peak_pct(peak: u8) -> Self {
        match peak {
            93..=u8::MAX => Self::Extreme,
            85..=92 => Self::Severe,
            70..=84 => Self::Moderate,
            55..=69 => Self::Minor,
            _ => Self::None,
        }
    }

    /// OASIS CAP 1.2 `<severity>` vocabulary.
    pub fn cap_severity(self) -> &'static str {
        match self {
            Self::None | Self::Minor => "Minor",
            Self::Moderate => "Moderate",
            Self::Severe => "Severe",
            Self::Extreme => "Extreme",
        }
    }
}

/// Expected societal impact (impact-based forecasting layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactLevel {
    Low,
    Moderate,
    High,
    Extreme,
}

impl ImpactLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Moderate => "moderate",
            Self::High => "high",
            Self::Extreme => "extreme",
        }
    }

    pub fn ordinal(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Moderate => 1,
            Self::High => 2,
            Self::Extreme => 3,
        }
    }

    pub fn max(self, other: Self) -> Self {
        if other.ordinal() > self.ordinal() {
            other
        } else {
            self
        }
    }
}

/// Civil-protection action layer (the "nivel de protección civil").
///
/// Mirrors the DMC / SENAPRED split: the meteorological hazard and the action level
/// are different products. In Phase 0 the action level is derived from the impact
/// level; later it may be raised by vulnerability and exposure modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CivilProtectionLevel {
    Informativo,
    Amarillo,
    Naranja,
    Rojo,
}

impl CivilProtectionLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Informativo => "informativo",
            Self::Amarillo => "amarillo",
            Self::Naranja => "naranja",
            Self::Rojo => "rojo",
        }
    }

    pub fn from_impact(impact: ImpactLevel) -> Self {
        match impact {
            ImpactLevel::Low => Self::Informativo,
            ImpactLevel::Moderate => Self::Amarillo,
            ImpactLevel::High => Self::Naranja,
            ImpactLevel::Extreme => Self::Rojo,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactIndicators {
    pub peak_pct: u8,
    pub wind_pct: u8,
    pub rain_pct: u8,
    pub raudal_pct: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImpactAssessment {
    pub level: ImpactLevel,
    pub expected: Vec<String>,
    /// Stable machine token; the human-readable explanation lives in docs/IBF.md.
    pub basis: String,
    pub indicators: ImpactIndicators,
}

fn impact_band(pct: u8) -> ImpactLevel {
    match pct {
        85..=u8::MAX => ImpactLevel::Extreme,
        70..=84 => ImpactLevel::High,
        55..=69 => ImpactLevel::Moderate,
        _ => ImpactLevel::Low,
    }
}

fn add_impact_items(
    level: &mut ImpactLevel,
    expected: &mut Vec<String>,
    band: ImpactLevel,
    items: &[&str],
) {
    *level = level.max(band);
    if band.ordinal() >= ImpactLevel::Moderate.ordinal() {
        for item in items {
            if !expected.iter().any(|e| e == item) {
                expected.push((*item).to_string());
            }
        }
    }
}

/// Impact-based assessment for the Phase 0 hazards (wind, torrential rain, raudal).
///
/// The matrix is expert-defined and deliberately conservative: it lists the impacts
/// that are plausible at each band, not a forecast of damage. It is a Phase 0
/// extension to the frozen SAP and does not alter its primary verification endpoint.
pub fn assess_impacts(
    hazard: &str,
    wind_pct: u8,
    rain_pct: u8,
    raudal_pct: u8,
) -> ImpactAssessment {
    let _ = hazard; // kept for call-site clarity and future hazard-specific weighting
    let mut level = ImpactLevel::Low;
    let mut expected: Vec<String> = Vec::new();

    let wind_band = impact_band(wind_pct);
    let wind_items: &[&str] = match wind_band {
        ImpactLevel::Extreme => &[
            "Daño estructural en techos livianos y tinglados",
            "Caída generalizada de árboles y postes",
            "Cortes de ANDE prolongados y riesgo para personas",
        ],
        ImpactLevel::High => &[
            "Voladura de techos y caída de árboles aislados",
            "Cortes de ANDE localizados",
            "Riesgo para motos y vehículos altos",
        ],
        ImpactLevel::Moderate => &[
            "Objetos sueltos desplazados",
            "Ramas y árboles jóvenes caídos",
            "Cortes puntuales de energía",
        ],
        ImpactLevel::Low => &[],
    };
    add_impact_items(&mut level, &mut expected, wind_band, wind_items);

    let rain_band = impact_band(rain_pct);
    let rain_items: &[&str] = match rain_band {
        ImpactLevel::Extreme => &[
            "Raudales y anegamientos generalizados",
            "Desborde de arroyos y cruces intransitables",
            "Riesgo de rescate y evacuación",
        ],
        ImpactLevel::High => &[
            "Raudales localizados y calles anegadas",
            "Interrupción de tránsito en zonas bajas",
        ],
        ImpactLevel::Moderate => &[
            "Anegamiento de calles en zonas bajas",
            "Visibilidad reducida por lluvia intensa",
        ],
        ImpactLevel::Low => &[],
    };
    add_impact_items(&mut level, &mut expected, rain_band, rain_items);

    let raudal_band = impact_band(raudal_pct);
    let raudal_items: &[&str] = match raudal_band {
        ImpactLevel::Extreme => &[
            "Raudales severos con riesgo de vida",
            "Evacuación preventiva en zonas ribereñas",
        ],
        ImpactLevel::High => &["Cruces de arroyos peligrosos y vehículos arrastrados"],
        ImpactLevel::Moderate => &["Acumulación de agua en cruces de arroyos"],
        ImpactLevel::Low => &[],
    };
    add_impact_items(&mut level, &mut expected, raudal_band, raudal_items);

    expected.truncate(6);

    ImpactAssessment {
        level,
        expected,
        basis: "expert_defined_phase0_uncalibrated".into(),
        indicators: ImpactIndicators {
            peak_pct: wind_pct.max(rain_pct).max(raudal_pct),
            wind_pct,
            rain_pct,
            raudal_pct,
        },
    }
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
#[allow(clippy::too_many_arguments)]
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
        suppressed = Some(format!(
            "Tope diario alcanzado ({}/{})",
            sent_today, prefs.max_per_day
        ));
    } else if level != "rojo" && mins_since_last < 20 {
        suppressed = Some(format!(
            "Histéresis activa ({mins_since_last} min < 20 min)"
        ));
    } else if level == "amarillo"
        && is_quiet_hour(local_hour, prefs.quiet_start_h, prefs.quiet_end_h)
    {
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
            wind_veer_deg: Some(45.0),
            cold_cloud_top: Some(true),
        }];
        assert_eq!(detect_wake_low(&one, 1), WakeLowStatus::InsufficientData);

        // Far station (> 60 km) should NOT trigger wake-low
        let far = vec![
            one[0].clone(),
            StationPressureObs {
                station_id: "BOQ".into(),
                lat: -21.0,
                lon: -61.0,
                delta_p_hpa_per_h: -5.0,
                amplitude_hpa: 10.0,
                wind_veer_deg: Some(45.0),
                cold_cloud_top: Some(true),
            },
        ];
        assert_eq!(detect_wake_low(&far, 2), WakeLowStatus::NotDetected);

        // Nearby station (< 60 km) triggers wake-low
        let two = vec![
            one[0].clone(),
            StationPressureObs {
                station_id: "OMBG".into(),
                lat: -25.33,
                lon: -57.51,
                delta_p_hpa_per_h: -4.2,
                amplitude_hpa: 9.0,
                wind_veer_deg: Some(50.0),
                cold_cloud_top: Some(true),
            },
        ];
        assert_eq!(detect_wake_low(&two, 2), WakeLowStatus::Detected);
    }

    #[test]
    fn test_wake_low_requires_veer_and_cold_cloud() {
        let base = StationPressureObs {
            station_id: "A".into(),
            lat: -25.24,
            lon: -57.52,
            delta_p_hpa_per_h: -5.0,
            amplitude_hpa: 9.0,
            wind_veer_deg: Some(10.0),
            cold_cloud_top: Some(true),
        };
        let mut b = base.clone();
        b.station_id = "B".into();
        b.lat = -25.33;
        b.wind_veer_deg = Some(45.0);
        assert_eq!(
            detect_wake_low(&[base.clone(), b.clone()], 2),
            WakeLowStatus::NotDetected
        );

        let mut warm = b.clone();
        warm.cold_cloud_top = Some(false);
        assert_eq!(detect_wake_low(&[b, warm], 2), WakeLowStatus::NotDetected);
    }

    #[test]
    fn test_wake_low_insufficient_network() {
        let s = StationPressureObs {
            station_id: "A".into(),
            lat: -25.24,
            lon: -57.52,
            delta_p_hpa_per_h: -5.0,
            amplitude_hpa: 9.0,
            wind_veer_deg: Some(45.0),
            cold_cloud_top: Some(true),
        };
        assert_eq!(detect_wake_low(&[s], 4), WakeLowStatus::InsufficientData);
    }

    #[test]
    fn test_goes_nadir_projection() {
        let (lat, lon) = goes_fixed_grid_to_latlon(0.0, 0.0, -75.2).unwrap();
        assert!(lat.abs() < 1e-6);
        assert!((lon - (-75.2)).abs() < 1e-6);
    }

    #[test]
    fn test_parallax_moves_cloud_toward_subsatellite_point() {
        // Apparent (surface) position of a 15 km overshooting top over Asuncion
        // is displaced SE; the correction must bring it back NW.
        let (lat_c, lon_c) = parallax_correct(-25.3, -57.6, 15_000.0, -75.2);
        assert!(lat_c > -25.3, "corrected cloud is displaced north");
        assert!(lon_c < -57.6, "corrected cloud is displaced west");
        let dlat_km = (lat_c - (-25.3)).abs() * 111.32;
        let dlon_km = (lon_c - (-57.6)).abs() * 111.32 * (-25.3_f64).to_radians().cos();
        let d = dlat_km.hypot(dlon_km);
        assert!((5.0..20.0).contains(&d), "parallax offset {d:.1} km");
        assert_eq!(parallax_correct(-25.3, -57.6, 0.0, -75.2), (-25.3, -57.6));
    }

    #[test]
    fn test_urban_weight_peaks_in_asuncion() {
        assert!(urban_basin_weight(-57.58, -25.30) > 0.9);
        assert!(urban_basin_weight(-60.0, -25.3) < 0.3);
        // The six public raudal hotspots stay at full susceptibility, while a
        // point ~40 km east of the metro is below the hotspot.
        assert!(urban_basin_weight(-57.602, -25.286) > 0.99);
        assert!(urban_basin_weight(-57.515, -25.341) > 0.99);
        assert!(urban_basin_weight(-57.60, -25.29) > urban_basin_weight(-57.10, -25.29));
        assert!(raudal_hotspot_weight(-57.602, -25.286) > 0.99);
        assert!(raudal_hotspot_weight(-60.0, -25.3) < 0.01);
    }

    #[test]
    fn test_corfidi_downshear_matches_r_module() {
        // R selftest P1: u850=0, v850=-15, u_mean=10, v_mean=0
        // -> propagation (10, 15), motion (20, 15), 90 km/h, bearing 53.13.
        let m = corfidi_downshear(0.0, -15.0, 10.0, 0.0);
        assert!((m.u_ms - 20.0).abs() < 1e-9);
        assert!((m.v_ms - 15.0).abs() < 1e-9);
        assert!((m.speed_kmh - 90.0).abs() < 1e-9);
        let dir = m.dir_to_deg.unwrap();
        assert!((dir - 53.130102).abs() < 1e-4, "bearing {dir}");
        let calm = corfidi_downshear(0.0, 0.0, 0.0, 0.0);
        assert_eq!(calm.speed_kmh, 0.0);
        assert!(calm.dir_to_deg.is_none());
    }

    #[test]
    fn test_hazard_cell_bounds() {
        let h = compute_hazard_cell(CellInputs {
            ens_rain_1mm: 0.85,
            ens_rain_15mm: 0.60,
            mucape_j_kg: 2400.0,
            cin_j_kg: 0.0,
            shear_0_6km_ms: 22.0,
            freezing_level_m: 3800.0,
            lapse_700_500_c_km: 6.5,
            antecedent_rain_24h_mm: 45.0,
            urban_basin_weight: 0.9,
            ens_gust_70kmh: 0.55,
            goes_bt_k: Some(205.0),
            glm_flashes: Some(12.0),
            btd_c08_c13_k: 0.0,
            btd_c13_c15_k: 0.0,
            cooling_k_per_min: 0.0,
        });
        assert!(h.storm_prob > 0.8);
        assert!(h.hail_proxy > 0.4);
        assert!(h.flash_flood_risk > 0.4);
    }

    #[test]
    fn test_dry_urban_basin_is_not_structurally_capped() {
        let h = compute_hazard_cell(CellInputs {
            ens_rain_15mm: 1.0,
            antecedent_rain_24h_mm: 0.0,
            urban_basin_weight: 1.0,
            ..hazard_base()
        });
        assert!(
            h.flash_flood_risk >= 0.55,
            "a dry urban basin with certain heavy rain must reach the high band, got {}",
            h.flash_flood_risk
        );
    }

    #[test]
    fn test_soil_moisture_mapping() {
        assert!((soil_moisture_to_antecedent_mm(0.10) - 0.0).abs() < 1e-6);
        assert!((soil_moisture_to_antecedent_mm(0.25) - 30.0).abs() < 1e-6);
        assert!((soil_moisture_to_antecedent_mm(0.40) - 60.0).abs() < 1e-6);
        assert_eq!(soil_moisture_to_antecedent_mm(0.05), 0.0);
        assert_eq!(soil_moisture_to_antecedent_mm(0.60), 60.0);
        assert_eq!(soil_moisture_to_antecedent_mm(f32::NAN), 0.0);
    }

    #[test]
    fn test_raudal_p30_adds_a_bounded_bonus() {
        let base = RaudalInputs {
            ens_rain_15mm: 0.5,
            ens_rain_30mm: 0.0,
            antecedent_rain_24h_mm: 30.0,
            urban_basin_weight: 1.0,
            wrf_rain_mmh: 0.0,
        };
        let no_p30 = compute_raudal_risk(base);
        let half_p30 = compute_raudal_risk(RaudalInputs {
            ens_rain_30mm: 0.5,
            ..base
        });
        assert!(half_p30 > no_p30);
        assert!((half_p30 / no_p30 - 1.10).abs() < 1e-6);
        // P30 cannot exceed P15: an inconsistent 1.0 is clamped to 0.5.
        let clamped = compute_raudal_risk(RaudalInputs {
            ens_rain_30mm: 1.0,
            ..base
        });
        assert!((clamped - half_p30).abs() < 1e-6);
        // The maximum bonus is +20% when P15 itself is 1.0.
        let full = RaudalInputs {
            ens_rain_15mm: 1.0,
            ens_rain_30mm: 0.0,
            ..base
        };
        let full_p30 = compute_raudal_risk(RaudalInputs {
            ens_rain_30mm: 1.0,
            ..full
        });
        assert!((full_p30 / compute_raudal_risk(full) - 1.20).abs() < 1e-6);
    }

    #[test]
    fn test_raudal_wrf_bonus_is_bounded() {
        let base = RaudalInputs {
            ens_rain_15mm: 0.5,
            ens_rain_30mm: 0.0,
            antecedent_rain_24h_mm: 30.0,
            urban_basin_weight: 1.0,
            wrf_rain_mmh: 0.0,
        };
        let no_wrf = compute_raudal_risk(base);
        let half = compute_raudal_risk(RaudalInputs {
            wrf_rain_mmh: 15.0,
            ..base
        });
        assert!((half / no_wrf - 1.10).abs() < 1e-6);
        let max = compute_raudal_risk(RaudalInputs {
            wrf_rain_mmh: 100.0,
            ..base
        });
        assert!((max / no_wrf - 1.20).abs() < 1e-6);
    }

    #[test]
    fn test_cin_suppresses_storm_probability() {
        let base = CellInputs {
            ens_rain_1mm: 0.8,
            ens_rain_15mm: 0.5,
            mucape_j_kg: 2500.0,
            cin_j_kg: 0.0,
            shear_0_6km_ms: 20.0,
            freezing_level_m: 3800.0,
            lapse_700_500_c_km: 6.5,
            antecedent_rain_24h_mm: 20.0,
            urban_basin_weight: 0.5,
            ens_gust_70kmh: 0.4,
            goes_bt_k: None,
            glm_flashes: None,
            btd_c08_c13_k: 0.0,
            btd_c13_c15_k: 0.0,
            cooling_k_per_min: 0.0,
        };
        let uncapped = compute_hazard_cell(base);
        let capped = compute_hazard_cell(CellInputs {
            cin_j_kg: 250.0,
            ..base
        });
        assert!(capped.storm_prob < uncapped.storm_prob - 0.1);
    }

    fn hazard_base() -> CellInputs {
        CellInputs {
            ens_rain_1mm: 0.6,
            ens_rain_15mm: 0.3,
            mucape_j_kg: 1800.0,
            cin_j_kg: 0.0,
            shear_0_6km_ms: 15.0,
            freezing_level_m: 4000.0,
            lapse_700_500_c_km: 6.0,
            antecedent_rain_24h_mm: 10.0,
            urban_basin_weight: 0.4,
            ens_gust_70kmh: 0.3,
            goes_bt_k: None,
            glm_flashes: None,
            btd_c08_c13_k: 0.0,
            btd_c13_c15_k: 0.0,
            cooling_k_per_min: 0.0,
        }
    }

    #[test]
    fn test_missing_goes_btd_and_cooling_leave_base_hazard_unchanged() {
        // With no satellite diagnostics the storm probability must be exactly
        // the pre-existing base combination of CAPE, shear and ensemble rain.
        let h = compute_hazard_cell(hazard_base());
        let cape_term = (1800.0_f32 / 2500.0).clamp(0.0, 1.0);
        let shear_term = (15.0_f32 / 20.0).clamp(0.0, 1.0);
        let expected = (0.55 * cape_term + 0.25 * shear_term + 0.20 * 0.6).clamp(0.0, 1.0);
        assert!((h.storm_prob - expected).abs() < 1e-6);

        // A negative BTD (the common moist/clear case) and a warming cloud top
        // are also neutral: they do not penalise the base probability.
        let btd_neg = compute_hazard_cell(CellInputs {
            btd_c08_c13_k: -12.0,
            ..hazard_base()
        });
        assert!((btd_neg.storm_prob - h.storm_prob).abs() < 1e-6);
        let warming = compute_hazard_cell(CellInputs {
            cooling_k_per_min: 2.5,
            ..hazard_base()
        });
        assert!((warming.storm_prob - h.storm_prob).abs() < 1e-6);
        assert!((warming.hail_proxy - h.hail_proxy).abs() < 1e-6);

        // The unused split-window BTD must not change the result either.
        let c13_c15 = compute_hazard_cell(CellInputs {
            btd_c13_c15_k: 3.0,
            ..hazard_base()
        });
        assert!((c13_c15.storm_prob - h.storm_prob).abs() < 1e-6);
    }

    #[test]
    fn test_goes_btd_and_cooling_raise_storm_monotonically() {
        let base = compute_hazard_cell(hazard_base());

        let btd_lo = compute_hazard_cell(CellInputs {
            btd_c08_c13_k: 2.0,
            ..hazard_base()
        });
        let btd_mid = compute_hazard_cell(CellInputs {
            btd_c08_c13_k: 5.0,
            ..hazard_base()
        });
        let btd_hi = compute_hazard_cell(CellInputs {
            btd_c08_c13_k: 12.0,
            ..hazard_base()
        });
        assert!(btd_lo.storm_prob > base.storm_prob);
        assert!(btd_mid.storm_prob > btd_lo.storm_prob);
        assert!(btd_hi.storm_prob > btd_mid.storm_prob);
        assert!(btd_hi.storm_prob <= 1.0);

        let cool_lo = compute_hazard_cell(CellInputs {
            cooling_k_per_min: -1.0,
            ..hazard_base()
        });
        let cool_mid = compute_hazard_cell(CellInputs {
            cooling_k_per_min: -2.5,
            ..hazard_base()
        });
        let cool_hi = compute_hazard_cell(CellInputs {
            cooling_k_per_min: -6.0,
            ..hazard_base()
        });
        assert!(cool_lo.storm_prob > base.storm_prob);
        assert!(cool_mid.storm_prob > cool_lo.storm_prob);
        assert!(cool_hi.storm_prob > cool_mid.storm_prob);
        assert!(cool_hi.storm_prob <= 1.0);

        // Rapid cooling also boosts the experimental hail proxy, never above 1.
        assert!(cool_hi.hail_proxy > base.hail_proxy);
        assert!(cool_hi.hail_proxy <= 1.0);

        // A NaN from a corrupt grid is treated as missing, not as evidence.
        let nan = compute_hazard_cell(CellInputs {
            btd_c08_c13_k: f32::NAN,
            cooling_k_per_min: f32::NAN,
            ..hazard_base()
        });
        assert!((nan.storm_prob - base.storm_prob).abs() < 1e-6);
    }

    #[test]
    fn test_warm_clear_satellite_does_not_penalise_storm() {
        let base = compute_hazard_cell(hazard_base());
        let warm = compute_hazard_cell(CellInputs {
            goes_bt_k: Some(280.0),
            glm_flashes: Some(0.0),
            ..hazard_base()
        });
        assert!((warm.storm_prob - base.storm_prob).abs() < 1e-6);
    }

    #[test]
    fn test_split_window_btd_nudges_hail_proxy_monotonically() {
        let base = compute_hazard_cell(hazard_base());

        // Zero and NaN are neutral: no split-window data must not move the
        // experimental proxy at all.
        let zero = compute_hazard_cell(CellInputs {
            btd_c13_c15_k: 0.0,
            ..hazard_base()
        });
        assert!((zero.hail_proxy - base.hail_proxy).abs() < 1e-6);
        let nan = compute_hazard_cell(CellInputs {
            btd_c13_c15_k: f32::NAN,
            ..hazard_base()
        });
        assert!((nan.hail_proxy - base.hail_proxy).abs() < 1e-6);

        // A large |BTD| raises the proxy slightly and monotonically; the sign
        // does not matter because only the split-window contrast counts.
        let small = compute_hazard_cell(CellInputs {
            btd_c13_c15_k: 4.0,
            ..hazard_base()
        });
        let large = compute_hazard_cell(CellInputs {
            btd_c13_c15_k: 12.0,
            ..hazard_base()
        });
        let neg_large = compute_hazard_cell(CellInputs {
            btd_c13_c15_k: -12.0,
            ..hazard_base()
        });
        assert!(small.hail_proxy > base.hail_proxy);
        assert!(large.hail_proxy > small.hail_proxy);
        assert!(large.hail_proxy <= 1.0);
        assert!(
            large.hail_proxy <= base.hail_proxy * 1.10 + 1e-6,
            "split-window term must stay bounded at +10 %"
        );
        assert!((large.hail_proxy - neg_large.hail_proxy).abs() < 1e-6);

        // The bounded multiplier must not touch storm probability: the
        // split-window difference is evidence only for the hail proxy.
        assert!((large.storm_prob - base.storm_prob).abs() < 1e-6);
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

    #[test]
    fn test_hazard_severity_has_five_classes() {
        assert_eq!(HazardSeverity::from_peak_pct(54), HazardSeverity::None);
        assert_eq!(HazardSeverity::from_peak_pct(60), HazardSeverity::Minor);
        assert_eq!(HazardSeverity::from_peak_pct(75), HazardSeverity::Moderate);
        assert_eq!(HazardSeverity::from_peak_pct(88), HazardSeverity::Severe);
        assert_eq!(HazardSeverity::from_peak_pct(95), HazardSeverity::Extreme);
        assert_eq!(HazardSeverity::Extreme.cap_severity(), "Extreme");
    }

    #[test]
    fn test_impact_matrix_extreme_wind() {
        let a = assess_impacts("severe_wind", 90, 10, 5);
        assert_eq!(a.level, ImpactLevel::Extreme);
        assert!(a.expected.iter().any(|s| s.contains("techos")));
        assert!(
            a.expected.iter().any(|s| s.contains("ANDE")),
            "impact matrix must anchor on utility outages"
        );
        assert_eq!(
            CivilProtectionLevel::from_impact(a.level),
            CivilProtectionLevel::Rojo
        );
        assert_eq!(a.basis, "expert_defined_phase0_uncalibrated");
    }

    #[test]
    fn test_impact_compound_union_is_bounded() {
        let a = assess_impacts("compound", 75, 75, 60);
        assert_eq!(a.level, ImpactLevel::High);
        assert!(a.expected.iter().any(|s| s.contains("techos")));
        assert!(a.expected.iter().any(|s| s.contains("anegad")));
        assert!(a.expected.len() <= 6, "impact copy must stay short");
        assert_eq!(
            CivilProtectionLevel::from_impact(a.level),
            CivilProtectionLevel::Naranja
        );
    }

    #[test]
    fn test_two_layer_levels_are_distinct_products() {
        // A severe hazard can map to a red action level, but the hazard class and
        // the civil-protection level remain separate fields with separate semantics.
        let hazard = HazardSeverity::from_peak_pct(86);
        let impact = assess_impacts("severe_wind", 86, 0, 0);
        let action = CivilProtectionLevel::from_impact(impact.level);
        assert_eq!(hazard, HazardSeverity::Severe);
        assert_eq!(action, CivilProtectionLevel::Rojo);
        assert_ne!(hazard.as_str(), action.as_str());
    }
}
