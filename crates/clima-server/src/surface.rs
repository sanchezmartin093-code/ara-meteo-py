//! Live surface observation parser (DMH EMAs JSON + METAR/SPECI raw text)
//! and rolling QNH pressure-tendency (`Δp/Δt`) tracker for wake-low detection.

use clima_core::{detect_wake_low, StationPressureObs};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Serialize)]
pub struct LiveStation {
    pub id: String,
    pub name: String,
    pub department: String,
    pub source: String, // "DMH_EMA" | "METAR"
    pub lat: f64,
    pub lon: f64,
    pub obs_local: String,
    pub temp_c: Option<f64>,
    pub rh_pct: Option<f64>,
    pub qnh_hpa: Option<f64>,
    pub delta_p_hpa_h: Option<f64>,
    pub wind_kmh: Option<f64>,
    pub gust_kmh: Option<f64>,
    pub wind_dir_deg: Option<f64>,
    pub precip_mm: Option<f64>,
    pub wx: Option<String>, // e.g. "TSRA", "TS", "RA"
    pub severity: String,   // "normal" | "rain" | "storm"
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveStationsSnapshot {
    pub updated_utc: String,
    pub n_stations: usize,
    pub n_storm_wx: usize,
    pub wake_low_triggered: bool,
    pub stations: Vec<LiveStation>,
}

#[derive(Default)]
pub struct PressureHistory {
    // station_id -> deque of (epoch_sec, qnh_hpa)
    series: BTreeMap<String, VecDeque<(u64, f64)>>,
}

impl PressureHistory {
    pub fn record_and_tendency(&mut self, id: &str, epoch_sec: u64, qnh: f64) -> Option<f64> {
        let q = self.series.entry(id.to_string()).or_default();
        if q.back().map(|&(t, _)| t != epoch_sec).unwrap_or(true) {
            q.push_back((epoch_sec, qnh));
        }
        while q.len() > 24 {
            q.pop_front();
        }
        // Look for an observation at least 15 minutes older
        for &(t_old, p_old) in q.iter() {
            if epoch_sec > t_old && (epoch_sec - t_old) >= 900 {
                let dt_h = (epoch_sec - t_old) as f64 / 3600.0;
                return Some(((qnh - p_old) / dt_h * 100.0).round() / 100.0);
            }
        }
        None
    }

    pub fn amplitude(&self, id: &str) -> f64 {
        let Some(q) = self.series.get(id) else {
            return 0.0;
        };
        let mut min_p = f64::INFINITY;
        let mut max_p = f64::NEG_INFINITY;
        for &(_, p) in q.iter() {
            if p < min_p {
                min_p = p;
            }
            if p > max_p {
                max_p = p;
            }
        }
        if min_p.is_finite() && max_p.is_finite() {
            max_p - min_p
        } else {
            0.0
        }
    }
}

fn parse_utc_to_epoch(s: &str) -> Option<u64> {
    // Parse "YYYY-MM-DDTHH:MM:SS+0000" or "YYYY-MM-DDTHH:MM:SSZ"
    if s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
    let days = days_from_civil(y, m, d);
    let secs = days * 86_400 + hh * 3_600 + mm * 60 + ss;
    u64::try_from(secs).ok()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn val_f64(v: &Value, path: &[&str]) -> Option<f64> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    cur.as_f64()
}

pub fn parse_dmh_emas(
    bytes: &[u8],
    epoch_sec: u64,
    history: &mut PressureHistory,
) -> Vec<LiveStation> {
    let Ok(root) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let Some(est) = root.get("estaciones").and_then(|v| v.as_object()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (code, item) in est {
        let meta = match item.get("metadatos") {
            Some(m) => m,
            None => continue,
        };
        let obs = match item.get("ultima_observacion") {
            Some(o) if !o.is_null() => o,
            _ => continue,
        };
        let lat = match meta.get("latitud").and_then(|v| v.as_f64()) {
            Some(v) => v,
            None => continue,
        };
        let lon = match meta.get("longitud").and_then(|v| v.as_f64()) {
            Some(v) => v,
            None => continue,
        };
        let obs_local = obs
            .get("fecha")
            .and_then(|f| f.get("local"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let obs_utc = obs
            .get("fecha")
            .and_then(|f| f.get("utc"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        // Strict freshness gate: discard stations older than 3 hours (10,800 s)
        let Some(obs_epoch) = parse_utc_to_epoch(obs_utc) else {
            continue;
        };
        if epoch_sec > obs_epoch && (epoch_sec - obs_epoch) > 10_800 {
            continue;
        }

        let name = meta
            .get("nombre")
            .and_then(|v| v.as_str())
            .unwrap_or(code)
            .to_string();
        let department = meta
            .get("departamento")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let temp_c = val_f64(obs, &["temperatura_aire", "valor"]);
        let rh_pct = val_f64(obs, &["humedad_relativa", "valor"]);
        let qnh_hpa = val_f64(obs, &["presion_qnh", "valor"]);
        let precip_mm = val_f64(obs, &["precipitacion", "valor"]);
        let wind_ms = val_f64(obs, &["velocidad_viento", "valor"]);
        let wind_kmh = wind_ms.map(|w| (w * 3.6 * 10.0).round() / 10.0);
        let wind_dir_deg = val_f64(obs, &["direccion_viento", "valor"]);

        let delta_p_hpa_h = qnh_hpa.and_then(|p| history.record_and_tendency(code, epoch_sec, p));

        let severity = if wind_kmh.unwrap_or(0.0) >= 60.0 || precip_mm.unwrap_or(0.0) >= 15.0 {
            "storm"
        } else if precip_mm.unwrap_or(0.0) > 0.2 {
            "rain"
        } else {
            "normal"
        };

        out.push(LiveStation {
            id: code.clone(),
            name,
            department,
            source: "DMH_EMA".into(),
            lat,
            lon,
            obs_local,
            temp_c,
            rh_pct,
            qnh_hpa,
            delta_p_hpa_h,
            wind_kmh,
            gust_kmh: None,
            wind_dir_deg,
            precip_mm,
            wx: None,
            severity: severity.into(),
        });
    }
    out
}

fn metar_coords(icao: &str) -> Option<(&'static str, &'static str, f64, f64)> {
    match icao {
        "SGAS" => Some(("Silvio Pettirossi (Luque)", "Central", -25.240, -57.519)),
        "SGES" => Some(("Guaraní (Ciudad del Este)", "Alto Paraná", -25.455, -54.843)),
        "SARP" => Some(("Posadas (AR)", "Misiones AR", -27.386, -55.971)),
        "SARC" => Some(("Corrientes (AR)", "Corrientes AR", -27.445, -58.762)),
        "SARE" => Some(("Resistencia (AR)", "Chaco AR", -27.450, -59.056)),
        _ => None,
    }
}

pub fn parse_metar_raw(
    bytes: &[u8],
    epoch_sec: u64,
    history: &mut PressureHistory,
) -> Vec<LiveStation> {
    let text = String::from_utf8_lossy(bytes);
    let mut latest_by_icao: BTreeMap<String, &str> = BTreeMap::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 3 && (tokens[0] == "METAR" || tokens[0] == "SPECI") {
            let icao = tokens[1].to_string();
            // First occurrence in aviationweather raw output is newest
            latest_by_icao.entry(icao).or_insert(line);
        }
    }

    let mut out = Vec::new();
    for (icao, line) in latest_by_icao {
        let Some((name, dept, lat, lon)) = metar_coords(&icao) else {
            continue;
        };
        let mut obs_time = String::new();
        let mut wind_kmh = None;
        let mut gust_kmh = None;
        let mut wind_dir = None;
        let mut qnh_hpa = None;
        let mut temp_c = None;
        let mut wx_tokens: Vec<&str> = Vec::new();

        for tok in line.split_whitespace() {
            if tok.ends_with('Z') && tok.len() == 7 {
                obs_time = tok.to_string();
            } else if tok.ends_with("KT") && tok.len() >= 7 {
                if let Ok(dir) = tok[..3].parse::<f64>() {
                    wind_dir = Some(dir);
                }
                let rest = &tok[3..tok.len() - 2];
                if let Some((spd_s, gst_s)) = rest.split_once('G') {
                    if let Ok(kt) = spd_s.parse::<f64>() {
                        wind_kmh = Some((kt * 1.852 * 10.0).round() / 10.0);
                    }
                    if let Ok(gkt) = gst_s.parse::<f64>() {
                        gust_kmh = Some((gkt * 1.852 * 10.0).round() / 10.0);
                    }
                } else if let Ok(kt) = rest.parse::<f64>() {
                    wind_kmh = Some((kt * 1.852 * 10.0).round() / 10.0);
                }
            } else if let Some(idx) = tok.find('Q') {
                // Handle both `Q1006` and glued `23/21Q1006`
                let qpart = &tok[idx + 1..];
                if qpart.len() == 4 {
                    if let Ok(q) = qpart.parse::<f64>() {
                        qnh_hpa = Some(q);
                    }
                }
                if idx > 0 && tok[..idx].contains('/') {
                    if let Some((t_s, _)) = tok[..idx].split_once('/') {
                        if let Ok(t) = t_s.replace('M', "-").parse::<f64>() {
                            temp_c = Some(t);
                        }
                    }
                }
            } else if tok.contains('/') && tok.len() <= 7 && !tok.starts_with("R") {
                if let Some((t_s, _)) = tok.split_once('/') {
                    if let Ok(t) = t_s.replace('M', "-").parse::<f64>() {
                        temp_c = Some(t);
                    }
                }
            } else if tok.contains("TS") || tok.contains("RA") || tok.contains("SH") {
                wx_tokens.push(tok);
            }
        }

        let delta_p_hpa_h = qnh_hpa.and_then(|p| history.record_and_tendency(&icao, epoch_sec, p));
        let wx = if wx_tokens.is_empty() {
            None
        } else {
            Some(wx_tokens.join(" "))
        };
        let severity = if wx.as_deref().map(|w| w.contains("TS")).unwrap_or(false)
            || gust_kmh.unwrap_or(0.0) >= 60.0
        {
            "storm"
        } else if wx.is_some() {
            "rain"
        } else {
            "normal"
        };

        out.push(LiveStation {
            id: icao,
            name: name.into(),
            department: dept.into(),
            source: "METAR".into(),
            lat,
            lon,
            obs_local: obs_time,
            temp_c,
            rh_pct: None,
            qnh_hpa,
            delta_p_hpa_h,
            wind_kmh,
            gust_kmh,
            wind_dir_deg: wind_dir,
            precip_mm: None,
            wx,
            severity: severity.into(),
        });
    }
    out
}

pub fn build_live_snapshot(
    updated_utc: String,
    stations: Vec<LiveStation>,
    history: &PressureHistory,
) -> LiveStationsSnapshot {
    let n_storm_wx = stations.iter().filter(|s| s.severity == "storm").count();
    let obs: Vec<StationPressureObs> = stations
        .iter()
        .filter_map(|s| {
            s.delta_p_hpa_h.map(|dp| StationPressureObs {
                station_id: s.id.clone(),
                lat: s.lat,
                lon: s.lon,
                delta_p_hpa_per_h: dp,
                amplitude_hpa: history.amplitude(&s.id),
            })
        })
        .collect();
    let wake_low_triggered = detect_wake_low(&obs);
    LiveStationsSnapshot {
        updated_utc,
        n_stations: stations.len(),
        n_storm_wx,
        wake_low_triggered,
        stations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_metar_glued_qnh_and_tsra() {
        let raw = b"SPECI SGAS 112115Z 03007KT 4000 TSRA SCT004 BKN020 FEW040CB 23/21Q1006\n";
        let mut hist = PressureHistory::default();
        let stations = parse_metar_raw(raw, 1_797_023_700, &mut hist);
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].id, "SGAS");
        assert_eq!(stations[0].qnh_hpa, Some(1006.0));
        assert_eq!(stations[0].temp_c, Some(23.0));
        assert_eq!(stations[0].wx.as_deref(), Some("TSRA"));
        assert_eq!(stations[0].severity, "storm");
    }
}
