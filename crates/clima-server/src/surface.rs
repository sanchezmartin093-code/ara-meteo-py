//! Live surface observation parser (DMH EMAs JSON + METAR/SPECI raw text)
//! and rolling QNH pressure-tendency (`Δp/Δt`) tracker for wake-low detection.

use clima_core::{detect_wake_low, StationPressureObs};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::f64::consts::PI;

/// Semi-diurnal barometric tide S2 (Paraguay): amplitude ~1.4 hPa, phase
/// ~10:00 local time. The detector must remove this astronomical signal before
/// attributing a pressure fall to a wake low.
const S2_AMPLITUDE_HPA: f64 = 1.4;
const S2_PHASE_LOCAL_H: f64 = 10.0;
const PARAGUAY_UTC_OFFSET_H: f64 = -3.0;
const MAX_PRESSURE_SAMPLES: usize = 48; // ~8 h at 10-min cadence
const MAX_WIND_SAMPLES: usize = 18; // ~3 h at 10-min cadence

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct PressureSample {
    epoch: u64,
    qnh: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub delta_p_60m_hpa_h: Option<f64>,
    pub wind_veer_deg: Option<f64>,
    pub wind_kmh: Option<f64>,
    pub gust_kmh: Option<f64>,
    pub wind_dir_deg: Option<f64>,
    pub precip_mm: Option<f64>,
    /// Rolling 24 h rain total from the EMA archive. `None` when no sample is
    /// available in the window; it is never imputed as dry.
    pub rain_24h_mm: Option<f64>,
    /// 5-day antecedent precipitation index (0.9 daily decay). `None` until
    /// enough archive history exists.
    pub api5_mm: Option<f64>,
    /// Hours spanned by the archived samples that feed `api5_mm` (max 120).
    /// Lets clients state how mature the index is instead of guessing.
    pub api5_hours: Option<f64>,
    pub wx: Option<String>, // e.g. "TSRA", "TS", "RA"
    pub severity: String,   // "normal" | "rain" | "storm"
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveStationsSnapshot {
    pub updated_utc: String,
    pub n_stations: usize,
    pub n_storm_wx: usize,
    pub wake_low_triggered: bool,
    pub wake_low_status: String,
    pub pressure_network_expected: usize,
    pub pressure_network_active: usize,
    pub stations: Vec<LiveStation>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct PressureHistory {
    // station_id -> chronological pressure samples (obs time, QNH)
    series: BTreeMap<String, VecDeque<PressureSample>>,
    // station_id -> chronological wind direction samples (obs time, degrees)
    wind: BTreeMap<String, VecDeque<(u64, f64)>>,
}

fn s2_tide_hpa(epoch_sec: u64) -> f64 {
    let utc_hour = (epoch_sec % 86_400) as f64 / 3_600.0;
    let local_hour = (utc_hour + PARAGUAY_UTC_OFFSET_H).rem_euclid(24.0);
    let omega = 2.0 * PI / 12.0; // 4*pi/24
    S2_AMPLITUDE_HPA * (omega * (local_hour - S2_PHASE_LOCAL_H)).cos()
}

fn corrected_tendency(now: PressureSample, old: PressureSample) -> Option<f64> {
    if now.epoch <= old.epoch {
        return None;
    }
    let dt_h = (now.epoch - old.epoch) as f64 / 3_600.0;
    if dt_h <= 0.0 {
        return None;
    }
    let p_now = now.qnh - s2_tide_hpa(now.epoch);
    let p_old = old.qnh - s2_tide_hpa(old.epoch);
    Some(((p_now - p_old) / dt_h * 100.0).round() / 100.0)
}

fn find_tendency(q: &VecDeque<PressureSample>, min_dt: u64, max_dt: u64) -> Option<f64> {
    let now = *q.back()?;
    // Iterate from the newest observation backwards: the previous bug picked
    // the oldest sample in the buffer and diluted 15-30 min wake-low falls.
    for old in q.iter().rev().skip(1) {
        let dt = now.epoch.saturating_sub(old.epoch);
        if dt >= min_dt && dt <= max_dt {
            return corrected_tendency(now, *old);
        }
    }
    None
}

impl PressureHistory {
    /// Record an observation indexed by its real observation time and return
    /// the S2-corrected short-term tendency (15-30 min window). Re-polling the
    /// same observation must not create a duplicate sample.
    pub fn record_and_tendency(&mut self, id: &str, obs_epoch: u64, qnh: f64) -> Option<f64> {
        let q = self.series.entry(id.to_string()).or_default();
        let sample = PressureSample {
            epoch: obs_epoch,
            qnh,
        };

        match q.back() {
            Some(last) if last.epoch == obs_epoch => {
                if let Some(last_mut) = q.back_mut() {
                    last_mut.qnh = qnh;
                }
            }
            Some(last) if last.epoch < obs_epoch => q.push_back(sample),
            Some(_) => {
                // Out-of-order observation: insert in chronological order and
                // drop exact duplicates.
                let pos = q
                    .iter()
                    .position(|s| s.epoch > obs_epoch)
                    .unwrap_or(q.len());
                if q.get(pos.saturating_sub(1)).map(|s| s.epoch) != Some(obs_epoch) {
                    q.insert(pos, sample);
                }
            }
            None => q.push_back(sample),
        }

        while q.len() > MAX_PRESSURE_SAMPLES {
            q.pop_front();
        }

        find_tendency(q, 900, 1_800).or_else(|| find_tendency(q, 600, 900))
    }

    /// S2-corrected 60-minute tendency for diagnostics.
    pub fn tendency_60m(&self, id: &str) -> Option<f64> {
        let q = self.series.get(id)?;
        find_tendency(q, 2_700, 4_500)
    }

    pub fn record_wind(&mut self, id: &str, obs_epoch: u64, direction_deg: f64) {
        if !direction_deg.is_finite() {
            return;
        }
        let w = self.wind.entry(id.to_string()).or_default();
        match w.back() {
            Some(&(t, _)) if t == obs_epoch => {
                if let Some(last) = w.back_mut() {
                    last.1 = direction_deg;
                }
            }
            Some(&(t, _)) if t < obs_epoch => w.push_back((obs_epoch, direction_deg)),
            Some(_) => {
                let pos = w
                    .iter()
                    .position(|&(t, _)| t > obs_epoch)
                    .unwrap_or(w.len());
                if w.get(pos.saturating_sub(1)).map(|&(t, _)| t) != Some(obs_epoch) {
                    w.insert(pos, (obs_epoch, direction_deg));
                }
            }
            None => w.push_back((obs_epoch, direction_deg)),
        }
        while w.len() > MAX_WIND_SAMPLES {
            w.pop_front();
        }
    }

    pub fn wind_veer(&self, id: &str) -> Option<f64> {
        let w = self.wind.get(id)?;
        let (now_t, now_dir) = *w.back()?;
        for &(old_t, old_dir) in w.iter().rev().skip(1) {
            let dt = now_t.saturating_sub(old_t);
            if (1_800..=3_600).contains(&dt) {
                let mut delta = (now_dir - old_dir + 540.0) % 360.0 - 180.0;
                if delta < -180.0 {
                    delta += 360.0;
                }
                return Some(delta.abs());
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
        for &PressureSample { epoch, qnh: p } in q.iter() {
            let p_corr = p - s2_tide_hpa(epoch);
            if p_corr < min_p {
                min_p = p_corr;
            }
            if p_corr > max_p {
                max_p = p_corr;
            }
        }
        if min_p.is_finite() && max_p.is_finite() {
            max_p - min_p
        } else {
            0.0
        }
    }

    pub fn n_stations(&self) -> usize {
        self.series.len()
    }

    /// Drop samples older than the detector windows. Called after restoring
    /// the history from disk so a restart never reuses a stale tendency.
    pub fn prune(&mut self, now_epoch: u64) {
        const PRESSURE_MAX_AGE_SEC: u64 = 8 * 3_600;
        const WIND_MAX_AGE_SEC: u64 = 3 * 3_600;
        self.series.retain(|_, q| {
            q.retain(|sample| now_epoch.saturating_sub(sample.epoch) <= PRESSURE_MAX_AGE_SEC);
            !q.is_empty()
        });
        self.wind.retain(|_, w| {
            w.retain(|&(epoch, _)| now_epoch.saturating_sub(epoch) <= WIND_MAX_AGE_SEC);
            !w.is_empty()
        });
    }
}

/// Rolling 120 h rain archive for the raudal antecedent. DMH EMA
/// `precipitacion` is treated as the accumulation since the previous 10-min
/// observation; re-polling the same observation time replaces it instead of
/// double-counting. A missing or non-finite value is never summed as zero.
#[derive(Default, Serialize, Deserialize)]
pub struct RainHistory {
    series: BTreeMap<String, VecDeque<RainSample>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct RainSample {
    epoch: u64,
    mm: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct RecentBurst {
    pub mm: f64,
    pub age_min: f64,
}

impl RainHistory {
    pub fn record(&mut self, id: &str, obs_epoch: u64, mm: f64) {
        // A single 10-min sample above 100 mm is physically implausible and
        // usually means the upstream field is a daily total or a rate, not an
        // accumulation. Ignore it rather than poisoning the 24 h sum.
        if !mm.is_finite() || mm < 0.0 || mm > 100.0 {
            return;
        }
        let q = self.series.entry(id.to_string()).or_default();
        // Re-polling any already archived observation (not only the newest)
        // must update that sample in place; inserting a second row at the same
        // epoch would double-count it in the 24 h sum / API5.
        if let Some(existing) = q.iter_mut().find(|s| s.epoch == obs_epoch) {
            existing.mm = mm;
            return;
        }
        let pos = q
            .iter()
            .position(|s| s.epoch > obs_epoch)
            .unwrap_or(q.len());
        q.insert(
            pos,
            RainSample {
                epoch: obs_epoch,
                mm,
            },
        );
        let newest = q.back().map(|s| s.epoch).unwrap_or(obs_epoch);
        while q
            .front()
            .map(|s| newest.saturating_sub(s.epoch) > 120 * 3_600)
            .unwrap_or(false)
        {
            q.pop_front();
        }
    }

    /// Drop samples older than 120 h and empty stations. Called after loading a
    /// persisted archive so a file from a previous season cannot leak into the
    /// current antecedent.
    pub fn prune(&mut self, now_epoch: u64) {
        let cutoff = now_epoch.saturating_sub(120 * 3_600);
        for q in self.series.values_mut() {
            while q.front().map(|s| s.epoch < cutoff).unwrap_or(false) {
                q.pop_front();
            }
        }
        self.series.retain(|_, q| !q.is_empty());
    }

    /// Peak 10-min accumulation for a station inside the recent window. A
    /// gauge-confirmed urban burst can take 30-120 min to drain; keeping the
    /// peak for up to 90 min (with a documented decay in the hazard pass)
    /// prevents the raudal signal from vanishing between station polls or
    /// when the gauge drops below storm severity.
    pub fn recent_burst(&self, id: &str, now_epoch: u64, window_sec: u64) -> Option<RecentBurst> {
        let q = self.series.get(id)?;
        let cutoff = now_epoch.saturating_sub(window_sec);
        let upper = now_epoch.saturating_add(600);
        let best = q
            .iter()
            .filter(|s| s.epoch >= cutoff && s.epoch <= upper && s.mm.is_finite() && s.mm >= 1.0)
            .max_by(|a, b| a.mm.total_cmp(&b.mm))?;
        let age_min = now_epoch.saturating_sub(best.epoch) as f64 / 60.0;
        Some(RecentBurst {
            mm: best.mm,
            age_min,
        })
    }

    /// Number of archived samples in the last 24 h.
    pub fn samples_24h(&self, id: &str, now_epoch: u64) -> usize {
        let Some(q) = self.series.get(id) else {
            return 0;
        };
        let cutoff = now_epoch.saturating_sub(24 * 3_600);
        q.iter().filter(|s| s.epoch >= cutoff).count()
    }

    /// Number of archived samples in the last 5 days.
    pub fn samples_5d(&self, id: &str, now_epoch: u64) -> usize {
        let Some(q) = self.series.get(id) else {
            return 0;
        };
        let cutoff = now_epoch.saturating_sub(5 * 24 * 3_600);
        q.iter().filter(|s| s.epoch >= cutoff).count()
    }

    fn coverage_hours_window(&self, id: &str, now_epoch: u64, window_sec: u64) -> Option<f64> {
        let q = self.series.get(id)?;
        let cutoff = now_epoch.saturating_sub(window_sec);
        let mut first = None;
        let mut last = None;
        for sample in q.iter().filter(|sample| sample.epoch >= cutoff) {
            first.get_or_insert(sample.epoch);
            last = Some(sample.epoch);
        }
        match (first, last) {
            (Some(start), Some(end)) => {
                Some((((end - start) as f64 / 3_600.0) * 10.0).round() / 10.0)
            }
            _ => None,
        }
    }

    /// Hours spanned by the samples inside the 5-day window. `None` when the
    /// station has no archived sample.
    pub fn coverage_hours_5d(&self, id: &str, now_epoch: u64) -> Option<f64> {
        self.coverage_hours_window(id, now_epoch, 5 * 24 * 3_600)
    }

    /// Hours spanned by the samples inside the 24 h window.
    pub fn coverage_hours_24h(&self, id: &str, now_epoch: u64) -> Option<f64> {
        self.coverage_hours_window(id, now_epoch, 24 * 3_600)
    }

    /// Expose `rain_24h_mm` only after at least ~45 min of real history
    /// (6 samples with 5-10 min cadence). Counting samples alone would let a
    /// 5-min OMBG feed open the gate after only 25-30 min.
    pub fn rain_24h_ready(&self, id: &str, now_epoch: u64) -> bool {
        self.samples_24h(id, now_epoch) >= 6
            && self
                .coverage_hours_24h(id, now_epoch)
                .map(|h| h >= 0.75)
                .unwrap_or(false)
    }

    /// Five-day antecedent precipitation index with 0.9 daily decay.
    /// Requires at least a full day of history: coverage span >= 23.5 h and
    /// enough samples for <=15 min average spacing (96), regardless of whether
    /// the station reports every 5 or 10 min.
    pub fn api5(&self, id: &str, now_epoch: u64) -> Option<f64> {
        let q = self.series.get(id)?;
        let cutoff = now_epoch.saturating_sub(5 * 24 * 3_600);
        let mut count = 0usize;
        let mut sum = 0.0;
        for sample in q.iter().filter(|sample| sample.epoch >= cutoff) {
            count += 1;
            let age_days = (now_epoch.saturating_sub(sample.epoch) as f64) / 86_400.0;
            sum += sample.mm * 0.9f64.powf(age_days);
        }
        let span_h = self.coverage_hours_5d(id, now_epoch);
        if count >= 96 && span_h.is_some_and(|h| h >= 23.5) {
            Some((sum * 10.0).round() / 10.0)
        } else {
            None
        }
    }

    /// Sum of the archived samples in the last 24 h. `None` means no sample in
    /// the window; a real zero is returned as `Some(0.0)`.
    pub fn total_24h(&self, id: &str, now_epoch: u64) -> Option<f64> {
        let q = self.series.get(id)?;
        let cutoff = now_epoch.saturating_sub(24 * 3_600);
        let mut any = false;
        let mut sum = 0.0;
        for s in q.iter().filter(|s| s.epoch >= cutoff) {
            any = true;
            sum += s.mm;
        }
        if any {
            Some((sum * 10.0).round() / 10.0)
        } else {
            None
        }
    }
}

pub(crate) fn parse_utc_to_epoch(s: &str) -> Option<u64> {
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

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m, d)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 30,
    }
}

fn shift_month(y: i64, m: i64, delta: i64) -> (i64, i64) {
    let idx = y * 12 + (m - 1) + delta;
    (idx.div_euclid(12), idx.rem_euclid(12) + 1)
}

/// METAR/SPECI timestamps are `DDHHMMZ` (no month/year). Resolve the closest
/// plausible calendar date around `now_epoch` instead of using the poll time.
fn parse_metar_obs_epoch(token: &str, now_epoch: u64) -> Option<u64> {
    if token.len() != 7 || !token.ends_with('Z') {
        return None;
    }
    let day: i64 = token.get(0..2)?.parse().ok()?;
    let hh: i64 = token.get(2..4)?.parse().ok()?;
    let mm: i64 = token.get(4..6)?.parse().ok()?;
    if !(1..=31).contains(&day) || hh > 23 || mm > 59 {
        return None;
    }

    let (y0, m0, _) = civil_from_days((now_epoch / 86_400) as i64);
    let mut best: Option<(u64, u64)> = None; // (abs_diff, epoch)
    for shift in [-1_i64, 0, 1] {
        let (yy, mm_month) = shift_month(y0, m0, shift);
        if day > days_in_month(yy, mm_month) {
            continue;
        }
        let secs = days_from_civil(yy, mm_month, day) * 86_400 + hh * 3_600 + mm * 60;
        if secs < 0 {
            continue;
        }
        let epoch = secs as u64;
        let diff = epoch.abs_diff(now_epoch);
        if best.map(|(d, _)| diff < d).unwrap_or(true) {
            best = Some((diff, epoch));
        }
    }
    best.map(|(_, epoch)| epoch)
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
    rain: &mut RainHistory,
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
        if let Some(mm) = precip_mm {
            rain.record(code, obs_epoch, mm);
        }
        // Require at least ~1 h of samples (6 x 10 min) before exposing a 24 h
        // total. This prevents a single stale/cumulative value from being
        // treated as a full-day accumulation after a restart.
        let rain_24h_mm = if rain.rain_24h_ready(code, epoch_sec) {
            rain.total_24h(code, epoch_sec)
        } else {
            None
        };
        let api5_mm = rain.api5(code, epoch_sec);
        let api5_hours = rain.coverage_hours_5d(code, epoch_sec);
        let wind_ms = val_f64(obs, &["velocidad_viento", "valor"]);
        let wind_kmh = wind_ms.map(|w| (w * 3.6 * 10.0).round() / 10.0);
        let wind_dir_deg = val_f64(obs, &["direccion_viento", "valor"]);

        if let Some(dir) = wind_dir_deg {
            history.record_wind(code, obs_epoch, dir);
        }
        let delta_p_hpa_h = qnh_hpa.and_then(|p| history.record_and_tendency(code, obs_epoch, p));
        let delta_p_60m_hpa_h = history.tendency_60m(code);
        let wind_veer_deg = history.wind_veer(code);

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
            delta_p_60m_hpa_h,
            wind_veer_deg,
            wind_kmh,
            gust_kmh: None,
            wind_dir_deg,
            precip_mm,
            rain_24h_mm,
            api5_mm,
            api5_hours,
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
        "SGCO" => Some(("Concepción (PY)", "Concepción", -23.4418, -57.4271)),
        "SGEN" => Some(("Encarnación (PY)", "Itapúa", -27.300, -55.900)),
        "SGGR" => Some(("Saltos del Guairá (PY)", "Canindeyú", -24.0333, -54.350)),
        "SGLV" => Some(("Puerto Casado (PY)", "Concepción", -22.2833, -57.9333)),
        "SGME" => Some(("Mariscal Estigarribia (PY)", "Boquerón", -22.0167, -60.600)),
        "SGPC" => Some(("Pozo Colorado (PY)", "Presidente Hayes", -23.500, -58.7833)),
        "SGPI" => Some(("Pilar (PY)", "Ñeembucú", -26.8815, -58.318)),
        "SGPJ" => Some(("Pedro Juan Caballero (PY)", "Amambay", -22.6414, -55.830)),
        "SGSJ" => Some(("San Juan Bautista (PY)", "Misiones", -26.6667, -57.1333)),
        "SGSP" => Some(("San Pedro (PY)", "San Pedro", -24.0833, -57.0833)),
        "SARP" => Some(("Posadas (AR)", "Misiones AR", -27.386, -55.971)),
        "SARC" => Some(("Corrientes (AR)", "Corrientes AR", -27.445, -58.762)),
        "SARE" => Some(("Resistencia (AR)", "Chaco AR", -27.450, -59.056)),
        "SARF" => Some(("Formosa (AR)", "Formosa AR", -26.2127, -58.2281)),
        "SARI" => Some(("Puerto Iguazú (AR)", "Misiones AR", -25.7373, -54.4734)),
        "SBPP" => Some(("Ponta Porã (BR)", "Mato Grosso do Sul BR", -22.550, -55.700)),
        "SBFI" => Some(("Foz do Iguaçu (BR)", "Paraná BR", -25.5167, -54.5833)),
        "SBCA" => Some(("Cascavel (BR)", "Paraná BR", -25.000, -53.500)),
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
        let mut obs_epoch = epoch_sec;
        let mut wind_kmh = None;
        let mut gust_kmh = None;
        let mut wind_dir = None;
        let mut qnh_hpa = None;
        let mut temp_c = None;
        let mut wx_tokens: Vec<&str> = Vec::new();

        for tok in line.split_whitespace() {
            if tok.ends_with('Z') && tok.len() == 7 {
                obs_time = tok.to_string();
                if let Some(epoch) = parse_metar_obs_epoch(tok, epoch_sec) {
                    obs_epoch = epoch;
                }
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
            } else if (tok.contains("TS") || tok.contains("RA") || tok.contains("SH"))
                && !tok.starts_with("RE")
            {
                // `RE*` is recent weather (RETS, RERA, REVCTS, RETSRA...), not
                // an active phenomenon; treating it as current rain/storm
                // fabricated active observations after the cell had left.
                wx_tokens.push(tok);
            }
        }

        if epoch_sec > obs_epoch && (epoch_sec - obs_epoch) > 10_800 {
            continue;
        }

        if let Some(dir) = wind_dir {
            history.record_wind(&icao, obs_epoch, dir);
        }
        let delta_p_hpa_h = qnh_hpa.and_then(|p| history.record_and_tendency(&icao, obs_epoch, p));
        let delta_p_60m_hpa_h = history.tendency_60m(&icao);
        let wind_veer_deg = history.wind_veer(&icao);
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
            delta_p_60m_hpa_h,
            wind_veer_deg,
            wind_kmh,
            gust_kmh,
            wind_dir_deg: wind_dir,
            precip_mm: None,
            rain_24h_mm: None,
            api5_mm: None,
            api5_hours: None,
            wx,
            severity: severity.into(),
        });
    }
    out
}

const OMBG_ID: &str = "OMBG";
const OMBG_NAME: &str = "Observatorio San Lorenzo (UNA)";
const OMBG_DEPARTMENT: &str = "Central";
const OMBG_LAT: f64 = -25.335;
const OMBG_LON: f64 = -57.516;
const OMBG_STALE_SEC: u64 = 10_800;
const INHG_TO_HPA: f64 = 33.863_886_666_7;
const MPH_TO_KMH: f64 = 1.609_344;
const INCH_TO_MM: f64 = 25.4;

fn ambient_num(row: &Value, key: &str) -> Option<f64> {
    row.get(key)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
}

fn ambient_daily_rain_in(row: &Value) -> Option<f64> {
    ambient_num(row, "dailyrainin").filter(|v| *v >= 0.0)
}

fn ambient_rain_increment_in(prev: &Value, cur: &Value) -> Option<f64> {
    let a = ambient_daily_rain_in(prev)?;
    let b = ambient_daily_rain_in(cur)?;
    Some(if b >= a { b - a } else { b.max(0.0) })
}

/// Parse the OMBG-UNA Ambient Weather proxy payload into a fresh `LiveStation`
/// and archive its interval rain increments.
///
/// The proxy returns an array of Ambient Weather rows (newest first) with
/// `dateutc` in milliseconds, temperatures in °F, winds in mph, pressure in
/// inHg and `dailyrainin` as a cumulative local-day total. The rain archive
/// stores the positive increments between adjacent rows so a re-poll is
/// idempotent; `precip_mm` is the accumulation over the 10 minutes ending at
/// the latest observation (the same semantics as the DMH EMA feed).
///
/// Returns `(fresh_stations, latest_obs_epoch)`. Stale observations are never
/// exposed as a live station, but the latest epoch is returned so `/api/sources`
/// can report the real age instead of labelling a stale archive as live.
pub fn parse_ombg_raw(
    bytes: &[u8],
    epoch_sec: u64,
    history: &mut PressureHistory,
    rain: &mut RainHistory,
) -> (Vec<LiveStation>, Option<u64>) {
    let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(bytes) else {
        return (Vec::new(), None);
    };
    let mut by_epoch: BTreeMap<u64, &Value> = BTreeMap::new();
    for row in &items {
        let Some(raw) = ambient_num(row, "dateutc") else {
            continue;
        };
        if raw <= 0.0 {
            continue;
        }
        // Ambient Weather reports epoch milliseconds; tolerate seconds too.
        let secs = if raw > 1e11 { raw / 1000.0 } else { raw };
        if !secs.is_finite() || secs <= 0.0 {
            continue;
        }
        by_epoch.insert(secs.round() as u64, row);
    }
    if by_epoch.is_empty() {
        return (Vec::new(), None);
    }
    let rows: Vec<(u64, &Value)> = by_epoch.iter().map(|(&e, &v)| (e, v)).collect();
    let latest_epoch = rows.last().map(|(e, _)| *e).unwrap_or(0);

    // Archive each interval's rain increment at its ending observation time.
    // Recording the whole payload is idempotent because RainHistory replaces
    // samples with the same epoch instead of duplicating them.
    for pair in rows.windows(2) {
        let (_, prev) = pair[0];
        let (next_epoch, cur) = pair[1];
        if let Some(delta_in) = ambient_rain_increment_in(prev, cur) {
            rain.record(OMBG_ID, next_epoch, delta_in * INCH_TO_MM);
        }
    }

    if epoch_sec > latest_epoch && (epoch_sec - latest_epoch) > OMBG_STALE_SEC {
        return (Vec::new(), Some(latest_epoch));
    }

    let latest = rows[rows.len() - 1].1;

    // Last-10-minute accumulation ending at the latest observation.
    let cutoff = latest_epoch.saturating_sub(600);
    let start = rows.iter().rposition(|(e, _)| *e <= cutoff).unwrap_or(0);
    let mut precip_mm = None;
    if start + 1 < rows.len() && latest_epoch.saturating_sub(rows[start].0) <= 1_800 {
        let mut mm = 0.0;
        let mut counted = false;
        for pair in rows[start..].windows(2) {
            if let Some(delta_in) = ambient_rain_increment_in(pair[0].1, pair[1].1) {
                mm += delta_in * INCH_TO_MM;
                counted = true;
            }
        }
        if counted {
            precip_mm = Some(mm);
        }
    }

    let obs_local = latest
        .get("date")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let temp_c =
        ambient_num(&latest, "tempf").map(|f| ((f - 32.0) * 5.0 / 9.0 * 10.0).round() / 10.0);
    let rh_pct = ambient_num(&latest, "humidity");
    let qnh_hpa =
        ambient_num(&latest, "baromrelin").map(|inhg| (inhg * INHG_TO_HPA * 10.0).round() / 10.0);
    let wind_kmh =
        ambient_num(&latest, "windspeedmph").map(|mph| (mph * MPH_TO_KMH * 10.0).round() / 10.0);
    let gust_kmh =
        ambient_num(&latest, "windgustmph").map(|mph| (mph * MPH_TO_KMH * 10.0).round() / 10.0);
    let wind_dir_deg = ambient_num(&latest, "winddir");

    if let Some(dir) = wind_dir_deg {
        history.record_wind(OMBG_ID, latest_epoch, dir);
    }
    let delta_p_hpa_h = qnh_hpa.and_then(|p| history.record_and_tendency(OMBG_ID, latest_epoch, p));
    let delta_p_60m_hpa_h = history.tendency_60m(OMBG_ID);
    let wind_veer_deg = history.wind_veer(OMBG_ID);
    let rain_24h_mm = if rain.rain_24h_ready(OMBG_ID, epoch_sec) {
        rain.total_24h(OMBG_ID, epoch_sec)
    } else {
        None
    };
    let api5_mm = rain.api5(OMBG_ID, epoch_sec);
    let api5_hours = rain.coverage_hours_5d(OMBG_ID, epoch_sec);

    let severity = if wind_kmh.unwrap_or(0.0) >= 60.0
        || gust_kmh.unwrap_or(0.0) >= 60.0
        || precip_mm.unwrap_or(0.0) >= 15.0
    {
        "storm"
    } else if precip_mm.unwrap_or(0.0) > 0.2 {
        "rain"
    } else {
        "normal"
    };

    (
        vec![LiveStation {
            id: OMBG_ID.into(),
            name: OMBG_NAME.into(),
            department: OMBG_DEPARTMENT.into(),
            source: "OMBG_UNA".into(),
            lat: OMBG_LAT,
            lon: OMBG_LON,
            obs_local,
            temp_c,
            rh_pct,
            qnh_hpa,
            delta_p_hpa_h,
            delta_p_60m_hpa_h,
            wind_veer_deg,
            wind_kmh,
            gust_kmh,
            wind_dir_deg,
            precip_mm,
            rain_24h_mm,
            api5_mm,
            api5_hours,
            wx: None,
            severity: severity.into(),
        }],
        Some(latest_epoch),
    )
}

pub fn build_live_snapshot(
    updated_utc: String,
    stations: Vec<LiveStation>,
    history: &PressureHistory,
    cold_cloud_top: Option<bool>,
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
                wind_veer_deg: history.wind_veer(&s.id),
                cold_cloud_top,
            })
        })
        .collect();
    let expected = history.n_stations().max(stations.len());
    let status = detect_wake_low(&obs, expected);
    LiveStationsSnapshot {
        updated_utc,
        n_stations: stations.len(),
        n_storm_wx,
        wake_low_triggered: status.triggered(),
        wake_low_status: status.as_str().into(),
        pressure_network_expected: expected,
        pressure_network_active: obs.len(),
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

    #[test]
    fn test_parse_metar_recent_weather_is_not_active() {
        let raw = b"METAR SGAS 181900Z 01016KT 9999 BKN027 FEW040TCU 35/27 Q1000 REVCTS\n";
        let mut hist = PressureHistory::default();
        let stations = parse_metar_raw(raw, 1_797_620_400, &mut hist);
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].wx, None, "REVCTS must not become current TS");
        assert_eq!(stations[0].severity, "normal");
    }

    #[test]
    fn test_pressure_tendency_uses_short_recent_window() {
        let mut hist = PressureHistory::default();
        let t0 = 1_797_000_000u64;
        // 90 minutes of slow fall, followed by a 15 hPa/h collapse.
        let series = [
            (0, 1010.0),
            (600, 1009.6),
            (1200, 1009.2),
            (1800, 1008.8),
            (2400, 1008.4),
            (3000, 1008.0),
            (3600, 1007.2),
            (4200, 1005.0),
        ];
        let mut last = None;
        for (dt, p) in series {
            last = hist.record_and_tendency("SGAS", t0 + dt, p);
        }
        let dp = last.expect("tendency");
        // The 20-minute window (t=3600 -> t=4200) is about -6.6 hPa/h before
        // the S2 correction (and ~-8 hPa/h after it). The old implementation
        // picked t=0 and reported only -3.6 hPa/h.
        assert!(dp < -5.0 && dp > -10.0, "unexpected tendency {dp}");
    }

    #[test]
    fn test_pressure_duplicate_observation_is_not_double_counted() {
        let mut hist = PressureHistory::default();
        let t = 1_797_000_000u64;
        assert!(hist.record_and_tendency("SGAS", t, 1008.0).is_none());
        assert!(hist.record_and_tendency("SGAS", t, 1008.1).is_none());
        assert_eq!(hist.n_stations(), 1);
        assert_eq!(hist.amplitude("SGAS"), 0.0); // last value replaced, not appended
        let dp = hist.record_and_tendency("SGAS", t + 1200, 1006.0).unwrap();
        assert!(dp < -5.0, "unexpected tendency {dp}");
    }

    #[test]
    fn test_s2_tide_is_removed_from_tendency() {
        let mut hist = PressureHistory::default();
        let t = 1_797_023_700u64; // 2026-12-11 21:15 UTC (18:15 local)
        let p1 = 1000.0 + s2_tide_hpa(t);
        let p2 = 1000.0 + s2_tide_hpa(t + 1_800);
        hist.record_and_tendency("SGAS", t, p1);
        let dp = hist.record_and_tendency("SGAS", t + 1_800, p2).unwrap();
        assert!(dp.abs() < 0.05, "S2 not removed: {dp}");
    }

    #[test]
    fn test_s2_tide_is_removed_from_amplitude() {
        let mut hist = PressureHistory::default();
        let t = 1_797_000_000u64;
        hist.record_and_tendency("SGAS", t, 1000.0 + s2_tide_hpa(t));
        hist.record_and_tendency("SGAS", t + 21_600, 1000.0 + s2_tide_hpa(t + 21_600));
        assert!(hist.amplitude("SGAS") < 0.01, "S2 inflates amplitude");
    }

    #[test]
    fn test_wind_veer() {
        let mut hist = PressureHistory::default();
        let t = 1_797_000_000u64;
        hist.record_wind("SGAS", t, 350.0);
        hist.record_wind("SGAS", t + 3_600, 20.0);
        let veer = hist.wind_veer("SGAS").unwrap();
        assert!((veer - 30.0).abs() < 1e-6, "veer {veer}");
    }

    #[test]
    fn test_metar_timestamp_is_observation_time() {
        let now = 1_797_023_700u64; // 21:15 UTC
        let obs = parse_metar_obs_epoch("112115Z", now).unwrap();
        assert_eq!(obs, now);
        let obs_prev = parse_metar_obs_epoch("112055Z", now).unwrap();
        assert_eq!(now - obs_prev, 1_200);
    }

    #[test]
    fn test_pressure_history_roundtrip_and_prune() {
        let mut hist = PressureHistory::default();
        let t = 1_797_000_000u64;
        hist.record_and_tendency("SGAS", t - 20 * 3_600, 1000.0);
        hist.record_and_tendency("SGAS", t - 1_500, 1000.0);
        hist.record_and_tendency("SGAS", t, 998.0);
        hist.record_wind("SGAS", t - 20 * 3_600, 100.0);
        hist.record_wind("SGAS", t - 3_600, 350.0);
        hist.record_wind("SGAS", t, 20.0);
        let json = serde_json::to_string(&hist).expect("serialize");
        let mut restored: PressureHistory = serde_json::from_str(&json).expect("deserialize");
        restored.prune(t);
        assert_eq!(restored.n_stations(), 1);
        assert!(
            restored.amplitude("SGAS") < 3.0,
            "prune kept stale 20 h sample"
        );
        let dp = restored
            .tendency_60m("SGAS")
            .or_else(|| restored.record_and_tendency("SGAS", t, 998.0));
        assert!(dp.is_none() || dp.unwrap().is_finite());
    }

    #[test]
    fn test_rain_archive_computes_api5_after_enough_history() {
        let mut rain = RainHistory::default();
        let t = 1_797_000_000u64;
        // 24 h of 10-min samples: 1 mm each, so the API5 gate opens.
        for i in 0..144u64 {
            rain.record("CEN01", t - i * 600, 1.0);
        }
        let api5 = rain.api5("CEN01", t).expect("api5");
        assert!(api5 > 0.0 && api5 < 144.0, "unexpected api5 {api5}");
        assert!(rain.samples_5d("CEN01", t) >= 144);
        let hours = rain.coverage_hours_5d("CEN01", t).expect("coverage");
        assert!(hours > 23.0 && hours <= 24.0, "unexpected coverage {hours}");
        // Too little history must not expose a value.
        let mut short = RainHistory::default();
        short.record("CEN01", t, 1.0);
        assert!(short.api5("CEN01", t).is_none());
        assert_eq!(short.coverage_hours_5d("CEN01", t), Some(0.0));
    }

    #[test]
    fn test_rain_archive_sums_24h_and_deduplicates() {
        let mut rain = RainHistory::default();
        let t = 1_797_000_000u64;
        assert!(rain.total_24h("CEN01", t).is_none());
        rain.record("CEN01", t - 7_200, 10.0);
        rain.record("CEN01", t - 3_600, 5.0);
        assert_eq!(rain.total_24h("CEN01", t), Some(15.0));
        assert_eq!(rain.samples_24h("CEN01", t), 2);
        // Re-polling the same observation time replaces, never adds.
        rain.record("CEN01", t - 3_600, 7.0);
        assert_eq!(rain.total_24h("CEN01", t), Some(17.0));
        // A sample older than 24 h is outside the window.
        rain.record("CEN01", t - 90_000, 50.0);
        assert_eq!(rain.total_24h("CEN01", t), Some(17.0));
        // Invalid values are ignored.
        rain.record("CEN01", t - 1_800, f64::NAN);
        rain.record("CEN01", t - 1_800, -3.0);
        rain.record("CEN01", t - 1_800, 150.0); // implausible 10-min total
        assert_eq!(rain.total_24h("CEN01", t), Some(17.0));

        // Re-polling an OLDER historical row (OMBG backfills whole windows)
        // updates it instead of inserting a duplicate with the same epoch.
        rain.record("CEN01", t - 7_200, 12.0);
        assert_eq!(rain.total_24h("CEN01", t), Some(19.0));
        assert_eq!(rain.samples_24h("CEN01", t), 2);
    }

    #[test]
    fn test_rain_archive_recent_burst_window() {
        let mut rain = RainHistory::default();
        let t = 1_797_000_000u64;
        rain.record("LUQUE", t - 7_000, 22.8); // 116 min ago, outside 90 min
        assert!(rain.recent_burst("LUQUE", t, 90 * 60).is_none());
        rain.record("LUQUE", t - 5_400, 16.0);
        let burst = rain.recent_burst("LUQUE", t, 90 * 60).expect("recent burst");
        assert!((burst.mm - 16.0).abs() < 1e-9);
        assert!((burst.age_min - 90.0).abs() < 1e-9);
        // A later smaller sample must not replace the peak inside the window.
        rain.record("LUQUE", t - 600, 0.9);
        let peak = rain.recent_burst("LUQUE", t, 90 * 60).expect("peak");
        assert!((peak.mm - 16.0).abs() < 1e-9);
        assert!((peak.age_min - 90.0).abs() < 1e-9);
        // Dry stations return None.
        rain.record("DRY", t - 300, 0.0);
        assert!(rain.recent_burst("DRY", t, 90 * 60).is_none());
    }

    #[test]
    fn test_parse_ombg_raw_converts_units_and_extracts_burst_rain() {
        let t_latest = 1_797_642_300u64; // 2026-12-19T01:05:00Z = 22:05 PY
        let t = |epoch: u64| epoch * 1000;
        let rows = [
            (t(t_latest - 3_600), 0.0),
            (t(t_latest - 3_300), 0.0),
            (t(t_latest - 3_000), 0.0),
            (t(t_latest - 2_700), 0.0),
            (t(t_latest - 2_400), 0.0),
            (t(t_latest - 2_100), 0.0),
            (t(t_latest - 1_800), 0.0),
            (t(t_latest - 1_500), 0.0),
            (t(t_latest - 1_200), 0.0),
            (t(t_latest - 900), 0.79),
            (t(t_latest - 600), 1.06),
            (t(t_latest - 300), 1.43),
            (t(t_latest), 1.71),
        ];
        let json_rows: Vec<String> = rows
            .iter()
            .map(|(ms, daily)| {
                format!(
                    r#"{{"dateutc":{ms},"date":"2026-12-19T01:05:00.000Z","tempf":73.4,"humidity":98,"windspeedmph":1.79,"windgustmph":10.29,"winddir":167,"baromrelin":29.787,"dailyrainin":{daily}}}"#
                )
            })
            .collect();
        let payload = format!("[{}]", json_rows.join(","));
        let mut hist = PressureHistory::default();
        let mut rain = RainHistory::default();
        let (stations, latest) =
            parse_ombg_raw(payload.as_bytes(), t_latest + 60, &mut hist, &mut rain);
        assert_eq!(latest, Some(t_latest));
        assert_eq!(stations.len(), 1);
        let st = &stations[0];
        assert_eq!(st.id, "OMBG");
        assert_eq!(st.source, "OMBG_UNA");
        // 21:55 -> 22:05 local: 1.71 - 1.06 in = 0.65 in = 16.51 mm.
        assert!((st.precip_mm.unwrap() - 16.51).abs() < 0.02);
        assert_eq!(st.severity, "storm");
        assert!((st.temp_c.unwrap() - 23.0).abs() < 0.1);
        assert!((st.wind_kmh.unwrap() - 2.9).abs() < 0.1);
        assert!((st.gust_kmh.unwrap() - 16.6).abs() < 0.1);
        assert!((st.qnh_hpa.unwrap() - 1008.8).abs() < 0.1);
        assert!((st.rain_24h_mm.unwrap() - 43.43).abs() < 0.05);
        // The dataset was also written to the rolling rain archive once.
        assert_eq!(rain.samples_24h("OMBG", t_latest + 60), 12);
        // 5-min samples must not open API5 at 12 h (old 144-sample gate bug).
        let mut short_api = RainHistory::default();
        for i in 0..144u64 {
            short_api.record("OMBG", t_latest - i * 300, 1.0);
        }
        assert!(short_api.api5("OMBG", t_latest).is_none());
        let mut short_rain = RainHistory::default();
        for i in 0..4u64 {
            short_rain.record("OMBG", t_latest - i * 300, 1.0);
        }
        assert!(!short_rain.rain_24h_ready("OMBG", t_latest));

        // The same payload becomes stale after three hours and is not exposed.
        let mut hist2 = PressureHistory::default();
        let mut rain2 = RainHistory::default();
        let (stale, epoch) = parse_ombg_raw(
            payload.as_bytes(),
            t_latest + 10_801,
            &mut hist2,
            &mut rain2,
        );
        assert!(stale.is_empty());
        assert_eq!(epoch, Some(t_latest));
    }
}
