//! Open public alert feeds for Ára Alert (JSON, OASIS CAP 1.2 XML, and RSS 2.0).
//!
//! All feeds carry `shadow = true` and an explicit non-official DMH disclaimer
//! while the system operates in experimental shadow verification mode.

use crate::archive::{compact_utc_stamp, format_epoch_utc};
use crate::runtime::{kill_switch_active, shadow_mode};
use clima_core::{
    assess_impacts, CivilProtectionLevel, GridSpec, HazardSeverity, HourlyFrame, ImpactAssessment,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub struct DeptDef {
    pub id: &'static str,
    pub name: &'static str,
    pub lon: f64,
    pub lat: f64,
}

pub const PY_DEPTS: &[DeptDef] = &[
    DeptDef {
        id: "ASU",
        name: "Asunción",
        lon: -57.635,
        lat: -25.282,
    },
    DeptDef {
        id: "CEN",
        name: "Central",
        lon: -57.500,
        lat: -25.450,
    },
    DeptDef {
        id: "COR",
        name: "Cordillera",
        lon: -57.050,
        lat: -25.230,
    },
    DeptDef {
        id: "PAR",
        name: "Paraguarí",
        lon: -57.150,
        lat: -25.950,
    },
    DeptDef {
        id: "GUA",
        name: "Guairá",
        lon: -56.250,
        lat: -25.800,
    },
    DeptDef {
        id: "CAA",
        name: "Caaguazú",
        lon: -55.900,
        lat: -25.300,
    },
    DeptDef {
        id: "CAZ",
        name: "Caazapá",
        lon: -56.100,
        lat: -26.350,
    },
    DeptDef {
        id: "NEE",
        name: "Ñeembucú",
        lon: -57.950,
        lat: -26.850,
    },
    DeptDef {
        id: "MIS",
        name: "Misiones",
        lon: -57.050,
        lat: -26.950,
    },
    DeptDef {
        id: "ITA",
        name: "Itapúa",
        lon: -55.850,
        lat: -27.050,
    },
    DeptDef {
        id: "APA",
        name: "Alto Paraná",
        lon: -54.850,
        lat: -25.450,
    },
    DeptDef {
        id: "SPE",
        name: "San Pedro",
        lon: -56.750,
        lat: -24.150,
    },
    DeptDef {
        id: "CAN",
        name: "Canindeyú",
        lon: -55.100,
        lat: -24.200,
    },
    DeptDef {
        id: "CON",
        name: "Concepción",
        lon: -57.200,
        lat: -23.150,
    },
    DeptDef {
        id: "AMA",
        name: "Amambay",
        lon: -55.950,
        lat: -22.750,
    },
    DeptDef {
        id: "PHA",
        name: "Pdte. Hayes",
        lon: -58.800,
        lat: -23.800,
    },
    DeptDef {
        id: "BOQ",
        name: "Boquerón",
        lon: -60.800,
        lat: -22.250,
    },
    DeptDef {
        id: "APY",
        name: "Alto Paraguay",
        lon: -59.050,
        lat: -20.650,
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct AlertArea {
    pub dept_id: String,
    pub dept_name: String,
    pub lon: f64,
    pub lat: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlertMessage {
    pub es: String,
    pub gn: String,
    pub en: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicAlert {
    pub alert_id: String,
    pub issued_at_utc: String,
    pub valid_from_utc: String,
    pub valid_to_utc: String,
    /// Legacy alias of `civil_protection_level`, kept for existing consumers.
    pub level: String,
    pub hazard: String,
    /// Meteorological severity layer (hazard), five classes.
    pub hazard_severity: String,
    /// Civil-protection action layer (separate product from the hazard).
    pub civil_protection_level: String,
    /// Impact-based assessment (expected impacts + indicators).
    pub impact: ImpactAssessment,
    /// Conservative sectoral breakdown; hazard-only, uncalibrated.
    pub sectoral_impacts: SectoralImpacts,
    pub probability: f64,
    pub area: AlertArea,
    pub triggers: Vec<String>,
    pub sources: Vec<String>,
    pub confidence: String,
    pub impact_action: String,
    pub why: String,
    pub shadow: bool,
    pub cap_url: String,
    pub message: AlertMessage,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlertsFeedJson {
    pub schema: &'static str,
    pub product: &'static str,
    pub license: &'static str,
    pub author: &'static str,
    pub official_authority: &'static str,
    pub disclaimer: &'static str,
    pub shadow_mode: bool,
    pub generated_utc: String,
    pub data_mode: String,
    pub alerts_count: usize,
    pub alerts: Vec<PublicAlert>,
}

#[derive(Debug, Clone, Deserialize)]
struct SectorLayerFile {
    bbox: [f64; 4],
    nx: usize,
    ny: usize,
    layers: BTreeMap<String, Vec<Option<f32>>>,
}

#[derive(Debug, Clone, Deserialize)]
struct RaudalLayerFile {
    bbox: [f64; 4],
    nx: usize,
    ny: usize,
    weight: Vec<Option<f32>>,
}

#[derive(Debug, Clone)]
struct GridWeight {
    bbox: [f64; 4],
    nx: usize,
    ny: usize,
    values: Vec<Option<f32>>,
    source: String,
}

impl GridWeight {
    fn sample(&self, lon: f64, lat: f64) -> Option<f32> {
        if self.nx < 2 || self.ny < 2 || self.values.len() != self.nx * self.ny {
            return None;
        }
        let [w, s, e, n] = self.bbox;
        if !(w..=e).contains(&lon) || !(s..=n).contains(&lat) {
            return None;
        }
        let fx = ((lon - w) / (e - w)).clamp(0.0, 1.0) * (self.nx - 1) as f64;
        let fy = ((n - lat) / (n - s)).clamp(0.0, 1.0) * (self.ny - 1) as f64;
        let ix = (fx.round() as usize).min(self.nx - 1);
        let iy = (fy.round() as usize).min(self.ny - 1);
        self.values
            .get(iy * self.nx + ix)
            .copied()
            .flatten()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    }
}

#[derive(Debug, Clone, Default)]
struct SectorLayers {
    power: Option<GridWeight>,
    road: Option<GridWeight>,
    outdoor: Option<GridWeight>,
    raudal: Option<GridWeight>,
}

fn load_sector_layers() -> SectorLayers {
    let mut out = SectorLayers::default();
    let sector_path = std::env::var("ARA_SECTOR_LAYERS")
        .unwrap_or_else(|_| "datos/static/sector_layers.json".into());
    if let Ok(bytes) = std::fs::read(&sector_path) {
        if let Ok(file) = serde_json::from_slice::<SectorLayerFile>(&bytes) {
            let make = |key: &str| {
                file.layers.get(key).map(|values| GridWeight {
                    bbox: file.bbox,
                    nx: file.nx,
                    ny: file.ny,
                    values: values.clone(),
                    source: format!("{sector_path}#{key}"),
                })
            };
            out.power = make("power_grid");
            out.road = make("road_mobility");
            out.outdoor = make("outdoor_safety");
        }
    }
    let raudal_path = std::env::var("ARA_RAUDAL_SUSCEPTIBILITY")
        .unwrap_or_else(|_| "datos/static/raudal_susceptibility.json".into());
    if let Ok(bytes) = std::fs::read(&raudal_path) {
        if let Ok(file) = serde_json::from_slice::<RaudalLayerFile>(&bytes) {
            out.raudal = Some(GridWeight {
                bbox: file.bbox,
                nx: file.nx,
                ny: file.ny,
                values: file.weight,
                source: raudal_path,
            });
        }
    }
    out
}

fn sector_layers() -> &'static SectorLayers {
    static LAYERS: OnceLock<SectorLayers> = OnceLock::new();
    LAYERS.get_or_init(load_sector_layers)
}

#[derive(Debug, Clone, Serialize)]
pub struct SectorImpact {
    pub level: &'static str,
    pub hazard_index: u8,
    pub vulnerability: Option<f32>,
    pub risk_index: Option<u8>,
    pub index: u8,
    pub driver: String,
    pub confidence: String,
    pub basis: &'static str,
    pub calibrated: bool,
    pub vulnerability_layer: Option<String>,
    pub vulnerability_status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct SectoralImpacts {
    pub urban_flash_flood_raudales: SectorImpact,
    pub power_grid: SectorImpact,
    pub road_mobility: SectorImpact,
    pub outdoor_safety: SectorImpact,
    pub overall: &'static str,
    pub aggregation: &'static str,
}

fn sector_level(index: u8) -> &'static str {
    if index >= 75 {
        "rojo"
    } else if index >= 55 {
        "naranja"
    } else if index >= 30 {
        "amarillo"
    } else {
        "informativo"
    }
}

fn sector_rank(level: &str) -> u8 {
    match level {
        "rojo" => 3,
        "naranja" => 2,
        "amarillo" => 1,
        _ => 0,
    }
}

fn sector_impact(
    hazard: u8,
    vulnerability: Option<f32>,
    vulnerability_layer: Option<String>,
    driver: String,
    confidence: &str,
) -> SectorImpact {
    let risk_index = vulnerability.map(|v| (hazard as f32 * v).round().clamp(0.0, 100.0) as u8);
    let index = risk_index.unwrap_or(hazard);
    SectorImpact {
        level: sector_level(index),
        hazard_index: hazard,
        vulnerability,
        risk_index,
        index,
        driver,
        confidence: confidence.to_string(),
        basis: "expert_defined_phase0_uncalibrated",
        calibrated: false,
        vulnerability_layer: vulnerability_layer.clone(),
        vulnerability_status: if vulnerability.is_some() {
            "static_open_data"
        } else {
            "not_available"
        },
    }
}

pub(crate) fn build_sectoral_impacts(
    wind: u8,
    rain: u8,
    raudal: u8,
    storm: u8,
    hail: u8,
    confidence: &str,
    lon: f64,
    lat: f64,
) -> SectoralImpacts {
    let layers = sector_layers();
    let urban_v = layers.raudal.as_ref().and_then(|layer| layer.sample(lon, lat));
    let power_v = layers.power.as_ref().and_then(|layer| layer.sample(lon, lat));
    let road_v = layers.road.as_ref().and_then(|layer| layer.sample(lon, lat));
    let outdoor_v = layers.outdoor.as_ref().and_then(|layer| layer.sample(lon, lat));

    let urban = rain.max(raudal);
    let power = wind.max(storm);
    let road = rain.max(raudal).max(wind);
    let outdoor = storm.max(wind).max(hail);

    let urban_impact = sector_impact(
        urban,
        urban_v,
        layers.raudal.as_ref().map(|layer| layer.source.clone()),
        format!("Raudal {raudal}% · lluvia {rain}%"),
        confidence,
    );
    let power_impact = sector_impact(
        power,
        power_v,
        layers.power.as_ref().map(|layer| layer.source.clone()),
        format!("Ráfagas {wind}% · tormenta {storm}%"),
        confidence,
    );
    let road_impact = sector_impact(
        road,
        road_v,
        layers.road.as_ref().map(|layer| layer.source.clone()),
        format!("Lluvia {rain}% · raudal {raudal}% · viento {wind}%"),
        confidence,
    );
    let outdoor_impact = sector_impact(
        outdoor,
        outdoor_v,
        layers.outdoor.as_ref().map(|layer| layer.source.clone()),
        format!("Tormenta {storm}% · viento {wind}% · granizo {hail}%"),
        confidence,
    );
    let overall = [
        urban_impact.level,
        power_impact.level,
        road_impact.level,
        outdoor_impact.level,
    ]
    .into_iter()
    .max_by_key(|level| sector_rank(level))
    .unwrap_or("informativo");
    SectoralImpacts {
        urban_flash_flood_raudales: urban_impact,
        power_grid: power_impact,
        road_mobility: road_impact,
        outdoor_safety: outdoor_impact,
        overall,
        aggregation: "max_sector_level",
    }
}

fn sample_grid_pct(values: &[u8], grid: &GridSpec, lon: f64, lat: f64) -> u8 {
    if values.is_empty() || grid.nx < 2 || grid.ny < 2 {
        return 0;
    }
    let [w, s, e, n] = grid.bbox;
    let fx = ((lon - w) / (e - w)).clamp(0.0, 1.0) * (grid.nx - 1) as f64;
    let fy = ((n - lat) / (n - s)).clamp(0.0, 1.0) * (grid.ny - 1) as f64;
    let ix = (fx.round() as usize).min(grid.nx - 1);
    let iy = (fy.round() as usize).min(grid.ny - 1);
    values.get(iy * grid.nx + ix).copied().unwrap_or(0)
}

pub fn evaluate_public_alerts(
    py_grid: &GridSpec,
    py_frames: &BTreeMap<String, HourlyFrame>,
    data_mode: &str,
    now_sec: u64,
    dept_filter: Option<&str>,
) -> Vec<PublicAlert> {
    // Fail closed: a kill switch must produce an empty feed, not a wrong alert.
    if kill_switch_active() {
        return Vec::new();
    }
    // Demo/fallback fields are never presented as live public warnings, even if
    // the VPS environment forgot to set SHADOW_MODE=true.
    let feed_shadow = shadow_mode() || data_mode != "live_gfs_gefs";
    let stamp = compact_utc_stamp(now_sec);
    let date_part = stamp.get(0..8).unwrap_or("20261211");
    let time_part = stamp.get(9..13).unwrap_or("0000");
    let issued = format_epoch_utc(now_sec);
    let valid_to = format_epoch_utc(now_sec + 3 * 3600);

    let mut alerts = Vec::new();
    let filter_upper = dept_filter.map(|s| s.trim().to_ascii_uppercase());

    for dept in PY_DEPTS {
        if let Some(ref f) = filter_upper {
            if !f.is_empty() && f != dept.id {
                continue;
            }
        }

        let mut max_wind = 0u8;
        let mut max_rain = 0u8;
        let mut max_raudal = 0u8;
        let mut max_storm = 0u8;
        let mut max_hail = 0u8;
        let mut best_hour = 0u32;

        for (h_str, frame) in py_frames {
            let h_num: u32 = h_str.parse().unwrap_or(0);
            if h_num > 6 {
                continue;
            }
            let w = sample_grid_pct(&frame.wind_gust, py_grid, dept.lon, dept.lat);
            let r = sample_grid_pct(&frame.rain, py_grid, dept.lon, dept.lat);
            let fl = sample_grid_pct(&frame.flash_flood, py_grid, dept.lon, dept.lat);
            let st = sample_grid_pct(&frame.storm, py_grid, dept.lon, dept.lat);
            let ha = sample_grid_pct(&frame.hail_proxy, py_grid, dept.lon, dept.lat);
            max_storm = max_storm.max(st);
            max_hail = max_hail.max(ha);
            if w > max_wind {
                max_wind = w;
                best_hour = h_num;
            }
            if r > max_rain {
                max_rain = r;
                if r >= max_wind {
                    best_hour = h_num;
                }
            }
            if fl > max_raudal {
                max_raudal = fl;
            }
        }

        let peak = max_wind.max(max_rain).max(max_raudal);
        if peak < 50 {
            continue;
        }

        let hazard = if max_wind >= 60 && (max_rain >= 60 || max_raudal >= 60) {
            "compound"
        } else if max_wind >= max_rain && max_wind >= max_raudal {
            "severe_wind"
        } else {
            "torrential_rain"
        };

        // Two-layer model: the hazard class describes the atmosphere; the action
        // level describes what civil protection should do. Phase 0 derives the
        // latter from the impact matrix, not directly from the hazard percentile.
        let hazard_severity = HazardSeverity::from_peak_pct(peak);
        let impact = assess_impacts(hazard, max_wind, max_rain, max_raudal);
        let action = CivilProtectionLevel::from_impact(impact.level);
        let level = action.as_str();

        let mut triggers = Vec::new();
        if max_wind >= 50 {
            triggers.push(format!("wind_gust_proxy>={max_wind}%"));
        }
        if max_rain >= 50 {
            triggers.push(format!("rain_proxy>={max_rain}%"));
        }
        if max_raudal >= 50 {
            triggers.push(format!("flash_flood_proxy>={max_raudal}%"));
        }
        if triggers.len() < 2 {
            triggers.push(format!("nowcast_window=+{best_hour}h"));
        }

        let sources = vec![
            format!("nwp:{data_mode}"),
            "goes19:abi_glm".to_string(),
            "surface:metar_ombg".to_string(),
        ];

        let confidence = if peak >= 75 { "medium" } else { "low" };
        let sectoral_impacts =
            build_sectoral_impacts(
                max_wind,
                max_rain,
                max_raudal,
                max_storm,
                max_hail,
                confidence,
                dept.lon,
                dept.lat,
            );

        let suffix = format!(
            "{:03}{:03}",
            dept.id.to_ascii_lowercase(),
            (peak as u32 * 7 + best_hour) % 1000
        );
        let alert_id = format!("ara-{date_part}T{time_part}Z-{suffix}");

        let msg_es = format!(
            "[{}] {} ({} · +{}h, máx {}%). Viento {}%, Lluvia {}%, Raudal {}%. Experimental NO OFICIAL DMH.",
            level.to_ascii_uppercase(),
            dept.name,
            hazard,
            best_hour,
            peak,
            max_wind,
            max_rain,
            max_raudal
        );
        let msg_gn = format!(
            "[{}] {} (+{} aravo, {}%). Yvytu {}%, Ama {}%. Nda'éi DMH tee.",
            level.to_ascii_uppercase(),
            dept.name,
            best_hour,
            peak,
            max_wind,
            max_rain
        );
        let msg_en = format!(
            "[{}] {} ({} · +{}h, peak {}%). Wind {}%, Rain {}%, Flash flood {}%. Experimental non-official DMH.",
            level.to_ascii_uppercase(),
            dept.name,
            hazard,
            best_hour,
            peak,
            max_wind,
            max_rain,
            max_raudal
        );

        let base_action = match hazard {
            "severe_wind" => {
                "Asegurá objetos sueltos y evitá zonas arboladas o tendidos eléctricos."
            }
            "torrential_rain" => "Evitá cruces de arroyos y calles con historial de raudal.",
            _ => "Buscá resguardo seguro, evitá raudales y desconectá equipos sensibles.",
        };
        let impact_action = match impact.expected.first() {
            Some(first) => format!("{base_action} Impacto esperado: {first}."),
            None => base_action.to_string(),
        };
        let why = format!(
            "GFS 0.25 + GOES-19 ABI/GLM + Superficie (viento {}%, lluvia {}%, raudal {}%)",
            max_wind, max_rain, max_raudal
        );

        alerts.push(PublicAlert {
            alert_id,
            issued_at_utc: issued.clone(),
            valid_from_utc: issued.clone(),
            valid_to_utc: valid_to.clone(),
            level: level.to_string(),
            hazard: hazard.to_string(),
            hazard_severity: hazard_severity.as_str().to_string(),
            civil_protection_level: action.as_str().to_string(),
            impact,
            sectoral_impacts,
            probability: ((peak as f64) / 100.0).clamp(0.0, 1.0),
            area: AlertArea {
                dept_id: dept.id.to_string(),
                dept_name: dept.name.to_string(),
                lon: dept.lon,
                lat: dept.lat,
            },
            triggers,
            sources,
            confidence: confidence.to_string(),
            impact_action,
            why,
            shadow: feed_shadow,
            cap_url: "https://www.ara-alert.com/api/alerts.cap.xml".to_string(),
            message: AlertMessage {
                es: msg_es,
                gn: msg_gn,
                en: msg_en,
            },
        });
    }

    alerts
}

pub fn build_alerts_json(
    py_grid: &GridSpec,
    py_frames: &BTreeMap<String, HourlyFrame>,
    data_mode: &str,
    generated_utc: &str,
    now_sec: u64,
    dept_filter: Option<&str>,
) -> AlertsFeedJson {
    let alerts = evaluate_public_alerts(py_grid, py_frames, data_mode, now_sec, dept_filter);
    AlertsFeedJson {
        schema: "https://www.ara-alert.com/schemas/alert.schema.json",
        product: "Ára Alert (ara-meteo-py)",
        license: "AGPL-3.0-or-later",
        author: "Martín Sánchez",
        official_authority: "DMH / DINAC Paraguay",
        disclaimer: "Experimental shadow-mode feed. NOT an official DMH warning.",
        shadow_mode: shadow_mode() || data_mode != "live_gfs_gefs",
        generated_utc: generated_utc.to_string(),
        data_mode: data_mode.to_string(),
        alerts_count: alerts.len(),
        alerts,
    }
}

pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn to_gsm7_ascii(input: &str, max_len: usize) -> String {
    let clean: String = input
        .chars()
        .map(|c| match c {
            'á' | 'Á' => 'a',
            'é' | 'É' => 'e',
            'í' | 'Í' => 'i',
            'ó' | 'Ó' => 'o',
            'ú' | 'Ú' | 'ü' | 'Ü' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ã' | 'Ã' => 'a',
            'ẽ' | 'Ẽ' => 'e',
            'ĩ' | 'Ĩ' => 'i',
            'õ' | 'Õ' => 'o',
            'ũ' | 'Ũ' => 'u',
            'ỹ' | 'Ỹ' => 'y',
            c if c.is_ascii() => c,
            _ => ' ',
        })
        .collect();
    clean.chars().take(max_len).collect()
}

fn cap_certainty(confidence: &str, probability: f64, probabilistic: bool) -> &'static str {
    if probabilistic && probability.is_finite() {
        // Gated by ARA_CAP_PROBABILITY_CERTAINTY. "Observed" is never used for a
        // forecast; it belongs to an observation, not a model output.
        if probability >= 0.80 {
            return "Likely";
        }
        if probability >= 0.50 {
            return "Possible";
        }
        return "Unlikely";
    }
    match confidence {
        "high" => "Likely",
        "medium" => "Possible",
        _ => "Unlikely",
    }
}

fn dept_polygon_wgs84(lat: f64, lon: f64) -> String {
    let d = 0.30;
    format!(
        "{:.3},{:.3} {:.3},{:.3} {:.3},{:.3} {:.3},{:.3} {:.3},{:.3}",
        lat - d,
        lon - d,
        lat - d,
        lon + d,
        lat + d,
        lon + d,
        lat + d,
        lon - d,
        lat - d,
        lon - d
    )
}

/// CAP 1.2 XSD requires an explicit numeric offset, not `Z`.
fn cap_time(value: &str) -> String {
    value
        .strip_suffix('Z')
        .map(|v| format!("{v}+00:00"))
        .unwrap_or_else(|| value.to_string())
}

pub fn build_alerts_cap_xml(
    py_grid: &GridSpec,
    py_frames: &BTreeMap<String, HourlyFrame>,
    data_mode: &str,
    now_sec: u64,
    dept_filter: Option<&str>,
    cell_broadcast_mode: bool,
) -> String {
    let alerts = evaluate_public_alerts(py_grid, py_frames, data_mode, now_sec, dept_filter);
    let feed_shadow = shadow_mode() || data_mode != "live_gfs_gefs";
    let probabilistic_certainty =
        crate::runtime::env_bool("ARA_CAP_PROBABILITY_CERTAINTY", false);
    let sent = format_epoch_utc(now_sec);
    let stamp = compact_utc_stamp(now_sec);

    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<alert xmlns=\"urn:oasis:names:tc:emergency:cap:1.2\">\n");
    xml.push_str(&format!(
        "  <identifier>ara-alert-feed-{}</identifier>\n",
        xml_escape(&stamp)
    ));
    xml.push_str("  <sender>alerts@ara-alert.com</sender>\n");
    xml.push_str(&format!(
        "  <sent>{}</sent>\n",
        xml_escape(&cap_time(&sent))
    ));
    xml.push_str(&format!(
        "  <status>{}</status>\n",
        if feed_shadow { "Test" } else { "Actual" }
    ));
    xml.push_str("  <msgType>Alert</msgType>\n");
    xml.push_str("  <scope>Public</scope>\n");
    xml.push_str("  <note>Experimental shadow-mode nowcasting by Ara Alert (Martin Sanchez). NOT an official DMH warning.</note>\n");

    if alerts.is_empty() {
        xml.push_str("  <info>\n");
        xml.push_str("    <language>es-PY</language>\n");
        xml.push_str("    <category>Met</category>\n");
        xml.push_str("    <event>Monitoreo Meteorologico</event>\n");
        xml.push_str("    <urgency>Future</urgency>\n");
        xml.push_str("    <severity>Minor</severity>\n");
        xml.push_str("    <certainty>Possible</certainty>\n");
        xml.push_str("    <senderName>Ara Alert (Experimental - NO OFICIAL DMH)</senderName>\n");
        xml.push_str("    <headline>Sin alertas activas sobre umbral en Paraguay</headline>\n");
        xml.push_str("    <description>Monitoreo continuo GOES-19, GFS y estaciones de superficie. Autoridad oficial: DMH/DINAC.</description>\n");
        xml.push_str("    <instruction>Seguí los avisos oficiales de la DMH-DINAC. No hay alertas activas sobre umbral.</instruction>\n");
        xml.push_str("    <area><areaDesc>Paraguay</areaDesc></area>\n");
        xml.push_str("  </info>\n");
    } else {
        for a in &alerts {
            // CAP <severity> is the hazard layer; the civil-protection action level
            // is exported separately as a CAP <parameter>.
            let severity = match a.hazard_severity.as_str() {
                "extreme" => "Extreme",
                "severe" => "Severe",
                "moderate" => "Moderate",
                _ => "Minor",
            };
            let certainty = cap_certainty(&a.confidence, a.probability, probabilistic_certainty);
            let event_es = match a.hazard.as_str() {
                "severe_wind" => "Viento Severo / Rafagas",
                "torrential_rain" => "Lluvia Intensa / Raudal",
                _ => "Tormenta Severa Compuesta",
            };
            let headline = if cell_broadcast_mode {
                to_gsm7_ascii(
                    &format!(
                        "[{}] {}: {}. {} NO OFICIAL DMH.",
                        a.level.to_ascii_uppercase(),
                        a.area.dept_name,
                        event_es,
                        a.impact_action
                    ),
                    155,
                )
            } else {
                a.message.es.clone()
            };
            let desc = if cell_broadcast_mode {
                to_gsm7_ascii(
                    &format!(
                        "{} Prob {:.0}%. {} Info: www.ara-alert.com. NO OFICIAL DMH.",
                        a.area.dept_name,
                        a.probability * 100.0,
                        a.impact_action
                    ),
                    355,
                )
            } else {
                format!(
                    "ID: {} | Probabilidad: {:.0}% | Evidencia: {} | Guarani: {}",
                    a.alert_id,
                    a.probability * 100.0,
                    a.why,
                    a.message.gn
                )
            };
            xml.push_str("  <info>\n");
            xml.push_str("    <language>es-PY</language>\n");
            xml.push_str("    <category>Met</category>\n");
            xml.push_str(&format!("    <event>{}</event>\n", xml_escape(event_es)));
            xml.push_str("    <urgency>Expected</urgency>\n");
            xml.push_str(&format!("    <severity>{severity}</severity>\n"));
            xml.push_str(&format!("    <certainty>{certainty}</certainty>\n"));
            xml.push_str(&format!(
                "    <effective>{}</effective>\n",
                xml_escape(&cap_time(&a.valid_from_utc))
            ));
            xml.push_str(&format!(
                "    <onset>{}</onset>\n",
                xml_escape(&cap_time(&a.valid_from_utc))
            ));
            xml.push_str(&format!(
                "    <expires>{}</expires>\n",
                xml_escape(&cap_time(&a.valid_to_utc))
            ));
            xml.push_str(
                "    <senderName>Ara Alert (Experimental - NO OFICIAL DMH)</senderName>\n",
            );
            xml.push_str(&format!(
                "    <headline>{}</headline>\n",
                xml_escape(&headline)
            ));
            xml.push_str(&format!(
                "    <description>{}</description>\n",
                xml_escape(&desc)
            ));
            xml.push_str(&format!(
                "    <instruction>{}</instruction>\n",
                xml_escape(&format!("{} NO OFICIAL DMH-DINAC.", a.impact_action))
            ));
            xml.push_str("    <web>https://www.ara-alert.com</web>\n");
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:civil_protection_level</valueName><value>{}</value></parameter>\n",
                xml_escape(&a.civil_protection_level)
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:hazard_severity</valueName><value>{}</value></parameter>\n",
                xml_escape(&a.hazard_severity)
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:impact_level</valueName><value>{}</value></parameter>\n",
                xml_escape(a.impact.level.as_str())
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:impact_basis</valueName><value>{}</value></parameter>\n",
                xml_escape(&a.impact.basis)
            ));
            if !a.impact.expected.is_empty() {
                xml.push_str(&format!(
                    "    <parameter><valueName>ARA:expected_impacts</valueName><value>{}</value></parameter>\n",
                    xml_escape(&a.impact.expected.join("; "))
                ));
            }
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:sector_overall</valueName><value>{}</value></parameter>\n",
                xml_escape(a.sectoral_impacts.overall)
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:sector_urban_flash_flood_raudales</valueName><value>{}</value></parameter>\n",
                xml_escape(a.sectoral_impacts.urban_flash_flood_raudales.level)
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:sector_power_grid</valueName><value>{}</value></parameter>\n",
                xml_escape(a.sectoral_impacts.power_grid.level)
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:sector_road_mobility</valueName><value>{}</value></parameter>\n",
                xml_escape(a.sectoral_impacts.road_mobility.level)
            ));
            xml.push_str(&format!(
                "    <parameter><valueName>ARA:sector_outdoor_safety</valueName><value>{}</value></parameter>\n",
                xml_escape(a.sectoral_impacts.outdoor_safety.level)
            ));
            xml.push_str("    <area>\n");
            xml.push_str(&format!(
                "      <areaDesc>{}, Paraguay</areaDesc>\n",
                xml_escape(&a.area.dept_name)
            ));
            xml.push_str(&format!(
                "      <polygon>{}</polygon>\n",
                dept_polygon_wgs84(a.area.lat, a.area.lon)
            ));
            xml.push_str(&format!(
                "      <circle>{:.3},{:.3} 35.0</circle>\n",
                a.area.lat, a.area.lon
            ));
            xml.push_str(&format!(
                "      <geocode><valueName>PY-DEPT</valueName><value>{}</value></geocode>\n",
                xml_escape(&a.area.dept_id)
            ));
            xml.push_str("    </area>\n");
            xml.push_str("  </info>\n");
        }
    }

    xml.push_str("</alert>\n");
    xml
}

pub fn build_alerts_rss(
    py_grid: &GridSpec,
    py_frames: &BTreeMap<String, HourlyFrame>,
    data_mode: &str,
    now_sec: u64,
    dept_filter: Option<&str>,
) -> String {
    let alerts = evaluate_public_alerts(py_grid, py_frames, data_mode, now_sec, dept_filter);
    let pub_date = format_epoch_utc(now_sec);

    let mut rss = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    rss.push_str("<rss version=\"2.0\">\n<channel>\n");
    rss.push_str(
        "  <title>Ára Alert — Feed Abierto de Alertas (Paraguay · Experimental)</title>\n",
    );
    rss.push_str("  <link>https://www.ara-alert.com</link>\n");
    rss.push_str("  <description>Nowcasting experimental de viento severo y lluvia torrencial. NO OFICIAL DMH. Licencia AGPL-3.0.</description>\n");
    rss.push_str("  <language>es-py</language>\n");
    rss.push_str(&format!(
        "  <lastBuildDate>{}</lastBuildDate>\n",
        xml_escape(&pub_date)
    ));

    if alerts.is_empty() {
        rss.push_str("  <item>\n");
        rss.push_str("    <title>Sin alertas activas sobre umbral en Paraguay</title>\n");
        rss.push_str("    <link>https://www.ara-alert.com</link>\n");
        rss.push_str(&format!(
            "    <guid isPermaLink=\"false\">ara-empty-{now_sec}</guid>\n"
        ));
        rss.push_str(&format!(
            "    <pubDate>{}</pubDate>\n",
            xml_escape(&pub_date)
        ));
        rss.push_str("    <description>Monitoreo continuo activo. Fuente oficial: DMH/DINAC.</description>\n");
        rss.push_str("  </item>\n");
    } else {
        for a in &alerts {
            rss.push_str("  <item>\n");
            rss.push_str(&format!(
                "    <title>{} · {} ({:.0}%)</title>\n",
                xml_escape(&a.level.to_ascii_uppercase()),
                xml_escape(&a.area.dept_name),
                a.probability * 100.0
            ));
            rss.push_str("    <link>https://www.ara-alert.com</link>\n");
            rss.push_str(&format!(
                "    <guid isPermaLink=\"false\">{}</guid>\n",
                xml_escape(&a.alert_id)
            ));
            rss.push_str(&format!(
                "    <pubDate>{}</pubDate>\n",
                xml_escape(&a.issued_at_utc)
            ));
            rss.push_str(&format!(
                "    <description>{} | GN: {}</description>\n",
                xml_escape(&a.message.es),
                xml_escape(&a.message.gn)
            ));
            rss.push_str("  </item>\n");
        }
    }

    rss.push_str("</channel>\n</rss>\n");
    rss
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cap_certainty_probability_mapping() {
        assert_eq!(cap_certainty("low", 0.0, false), "Unlikely");
        assert_eq!(cap_certainty("high", 0.0, false), "Likely");
        assert_eq!(cap_certainty("high", 0.10, true), "Unlikely");
        assert_eq!(cap_certainty("low", 0.50, true), "Possible");
        assert_eq!(cap_certainty("low", 0.80, true), "Likely");
        assert_eq!(cap_certainty("medium", f64::NAN, true), "Possible");
    }

    fn mock_grid_and_frames() -> (GridSpec, BTreeMap<String, HourlyFrame>) {
        let grid = GridSpec {
            bbox: [-63.5, -28.5, -53.5, -19.0],
            nx: 10,
            ny: 10,
        };
        let n = grid.nx * grid.ny;
        let mut frame = clima_core::compute_hourly_frame(&grid, 0);
        frame.rain = vec![82; n];
        frame.storm = vec![85; n];
        frame.flash_flood = vec![65; n];
        frame.wind_gust = vec![88; n];
        let mut map = BTreeMap::new();
        map.insert("0".to_string(), frame);
        (grid, map)
    }

    #[test]
    fn cap_xml_and_rss_render_valid_structure() {
        let (grid, frames) = mock_grid_and_frames();
        let json_feed = build_alerts_json(
            &grid,
            &frames,
            "test_mock",
            "2026-12-11T20:00:00Z",
            1797019200,
            Some("CEN"),
        );
        assert_eq!(json_feed.alerts_count, 1);
        assert_eq!(json_feed.alerts[0].area.dept_id, "CEN");
        assert!(json_feed.alerts[0].shadow);
        // Two-layer product: hazard, impact and action are separate fields.
        assert_eq!(json_feed.alerts[0].hazard_severity, "severe");
        assert_eq!(json_feed.alerts[0].civil_protection_level, "rojo");
        assert_eq!(json_feed.alerts[0].level, "rojo");
        assert_eq!(
            json_feed.alerts[0].impact.level,
            clima_core::ImpactLevel::Extreme
        );
        assert!(json_feed.alerts[0]
            .impact
            .expected
            .iter()
            .any(|s| s.contains("ANDE")));
        assert_eq!(json_feed.alerts[0].sectoral_impacts.power_grid.level, "rojo");
        assert_eq!(json_feed.alerts[0].sectoral_impacts.overall, "rojo");
        assert!(matches!(
            json_feed.alerts[0]
                .sectoral_impacts
                .power_grid
                .vulnerability_status,
            "static_open_data" | "not_available"
        ));

        let cap = build_alerts_cap_xml(&grid, &frames, "test_mock", 1797019200, Some("CEN"), false);
        assert!(cap.contains("urn:oasis:names:tc:emergency:cap:1.2"));
        assert!(cap.contains("<severity>Severe</severity>"));
        assert!(cap.contains("ARA:civil_protection_level"));
        assert!(cap.contains("<value>rojo</value>"));
        assert!(cap.contains("ARA:impact_level"));
        assert!(cap.contains("<value>extreme</value>"));
        assert!(cap.contains("ARA:expected_impacts"));
        assert!(cap.contains("ARA:sector_overall"));
        assert!(cap.contains("ARA:sector_power_grid"));
        assert!(cap.contains("<polygon>"));
        assert!(cap.contains("<instruction>"));
        assert!(cap.contains("<onset>"));
        assert!(cap.contains("+00:00"));
        assert!(!cap.contains("Z</sent>"));
        assert!(cap.find("<effective>").unwrap() < cap.find("<senderName>").unwrap());
        assert!(cap.contains("NO OFICIAL DMH"));

        let cap_cb =
            build_alerts_cap_xml(&grid, &frames, "test_mock", 1797019200, Some("CEN"), true);
        assert!(cap_cb.contains("NO OFICIAL DMH."));

        let rss = build_alerts_rss(&grid, &frames, "test_mock", 1797019200, Some("CEN"));
        assert!(rss.contains("<rss version=\"2.0\">"));
        assert!(rss.contains("Central"));
    }

    #[test]
    fn all_departments_are_inside_the_national_grid() {
        let b = clima_core::BBox::PARAGUAY_NATIONAL;
        for dept in PY_DEPTS {
            assert!(
                dept.lon >= b.west
                    && dept.lon <= b.east
                    && dept.lat >= b.south
                    && dept.lat <= b.north,
                "{} ({}, {}) outside national grid",
                dept.name,
                dept.lon,
                dept.lat
            );
        }
        assert_eq!(PY_DEPTS.len(), 18); // 17 departments + Asunción
    }

    #[test]
    fn alert_json_matches_published_schema() {
        let (grid, frames) = mock_grid_and_frames();
        let feed = build_alerts_json(
            &grid,
            &frames,
            "test_mock",
            "2026-12-11T20:00:00Z",
            1797019200,
            Some("CEN"),
        );
        let alert = serde_json::to_value(&feed.alerts[0]).expect("serialize alert");
        let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/alert.schema.json");
        let schema: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&schema_path).expect("read alert schema"),
        )
        .expect("parse alert schema");

        let required: Vec<&str> = schema["required"]
            .as_array()
            .expect("schema required array")
            .iter()
            .map(|v| v.as_str().expect("required entry"))
            .collect();
        let props = schema["properties"].as_object().expect("schema properties");
        let obj = alert.as_object().expect("alert object");

        for key in required {
            assert!(obj.contains_key(key), "alert missing schema field: {key}");
        }
        for key in obj.keys() {
            assert!(
                props.contains_key(key),
                "alert field not declared in schema (additionalProperties: false): {key}"
            );
        }
    }

    #[test]
    fn cap_validates_against_oasis_xsd_when_xmllint_available() {
        if std::process::Command::new("xmllint")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("xmllint not available; skipping CAP XSD validation");
            return;
        }
        let (grid, frames) = mock_grid_and_frames();
        let cap = build_alerts_cap_xml(&grid, &frames, "test_mock", 1797019200, Some("CEN"), false);
        let xsd =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/CAP-v1.2.xsd");
        let path = std::env::temp_dir().join(format!("ara_cap_test_{}.xml", std::process::id()));
        std::fs::write(&path, cap).unwrap();
        let out = std::process::Command::new("xmllint")
            .args(["--noout", "--schema"])
            .arg(&xsd)
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            out.status.success(),
            "CAP XSD validation failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn xml_escape_handles_special_chars() {
        assert_eq!(
            xml_escape("a & b <c> \"d\""),
            "a &amp; b &lt;c&gt; &quot;d&quot;"
        );
    }
}
