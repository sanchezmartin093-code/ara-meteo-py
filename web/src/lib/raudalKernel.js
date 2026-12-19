// Street-level raudal diagnostic kernel.
//
// This is a JavaScript port of the Raudales_AMA_PY NRCS + rational + Manning
// screening kernel. It is deliberately simple and transparent: it converts an
// observed or nowcast rain rate into street depth, velocity and h*v. It is not
// a 2D hydraulic model and it does not claim calibrated probabilities.

const MANNING_N = 0.016;
const MAX_DEPTH_M = 2.0;
const MIN_SLOPE = 0.001;

export function clamp01(value) {
  return Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
}

export function nrcsRunoffMm(pMm, cn) {
  const p = Math.max(0, Number(pMm) || 0);
  const curve = Math.min(100, Math.max(1, Number(cn) || 1));
  const s = 25400 / curve - 254;
  const ia = 0.2 * s;
  if (p <= ia) return 0;
  return Math.min(p, ((p - ia) ** 2) / (p + 0.8 * s));
}

export function runoffCoefficient(pMm, cn) {
  const p = Math.max(0, Number(pMm) || 0);
  return p > 0 ? nrcsRunoffMm(p, cn) / p : 0;
}

export function manningFlow(depth, width, slope, n = MANNING_N) {
  const h = Math.max(0, depth);
  const w = Math.max(0.1, width);
  const area = w * h;
  const radius = area / (w + 2 * h);
  return (1 / n) * area * radius ** (2 / 3) * Math.sqrt(Math.max(slope, MIN_SLOPE));
}

export function manningDepth(q, width, slope, n = MANNING_N, maxDepth = MAX_DEPTH_M) {
  const flow = Number(q) || 0;
  if (flow <= 0) return 0;
  let lo = 1e-9;
  let hi = maxDepth;
  if (manningFlow(hi, width, slope, n) <= flow) return maxDepth;
  for (let i = 0; i < 32; i += 1) {
    const mid = (lo + hi) / 2;
    if (manningFlow(mid, width, slope, n) < flow) lo = mid;
    else hi = mid;
  }
  return (lo + hi) / 2;
}

/**
 * Compute street depth, velocity and h*v for one segment.
 *
 * @param {object} segment static segment properties
 * @param {number} rainMmH effective rain rate (mm/h)
 * @param {number} durationMin storm duration (min)
 * @param {number} drainageM3s local drainage capacity (m3/s)
 */
export function streetHazard(segment, rainMmH, durationMin = 60, drainageM3s = 0) {
  const intensity = Math.max(0, Number(rainMmH) || 0);
  const duration = Math.max(1, Number(durationMin) || 60);
  const pMm = intensity * duration / 60;
  const cn = Math.min(100, Math.max(30, Number(segment.cn) || 80));
  const areaHa = Math.max(0.01, Number(segment.area_aportante_ha) || 0.01);
  const width = Math.max(1, Number(segment.ancho_m) || 6);
  const slopePct = Math.max(0.1, Number(segment.pendiente_pct) || 1);
  const coefficient = runoffCoefficient(pMm, cn);
  const qRain = 0.002778 * coefficient * intensity * areaHa;
  const qStreet = Math.max(0, qRain - Math.max(0, Number(drainageM3s) || 0));
  const depth = manningDepth(qStreet, width, slopePct / 100);
  const velocity = depth > 0 ? qStreet / (width * depth) : 0;
  return {
    rain_mm_h: Math.round(intensity * 10) / 10,
    depth_m: Math.round(depth * 1000) / 1000,
    velocity_ms: Math.round(velocity * 100) / 100,
    hv: Math.round(depth * velocity * 1000) / 1000,
  };
}

/**
 * Map h*v to a 0–100 display index. 0.5 m2/s (the lethal class floor) maps to
 * 100; the value is a screening index, not a probability.
 */
export function hazardIndexFromHv(hv) {
  return Math.round(clamp01((Number(hv) || 0) / 0.5) * 100);
}

export function stationAgeMinutes(station, nowMs = Date.now()) {
  const raw = station?.obs_local || station?.obs_utc || station?.timestamp_utc;
  if (!raw) return null;
  const normalized = String(raw).replace(/([+-]\d{2})(\d{2})$/, "$1:$2");
  const epoch = Date.parse(normalized);
  if (!Number.isFinite(epoch)) return null;
  return Math.max(0, (nowMs - epoch) / 60000);
}

export function cnAdjusted(cn, api5Mm) {
  const curve = Math.min(100, Math.max(1, Number(cn) || 1));
  const api5 = Number(api5Mm);
  if (!Number.isFinite(api5)) return curve;
  if (api5 < 13) return Math.min(100, Math.max(1, (4.2 * curve) / (10 - 0.058 * curve)));
  if (api5 > 28) return Math.min(100, Math.max(1, (23 * curve) / (10 + 0.13 * curve)));
  return curve;
}

/**
 * Inverse-distance weighted rain and API5 from fresh stations. Returns zero
 * when no station is within the radius or all stations are stale.
 */
export function interpolateRain(stations, lon, lat, options = {}) {
  const maxAgeMinutes = Number(options.maxAgeMinutes) || 60;
  const maxDistanceKm = Number(options.maxDistanceKm) || 80;
  const nowMs = Number(options.nowMs) || Date.now();
  const radiusDeg = maxDistanceKm / 111;
  let weightSum = 0;
  let rainSum = 0;
  let api5Weighted = 0;
  let api5WeightSum = 0;
  let rain24Weighted = 0;
  let rain24WeightSum = 0;
  let api5Hours = null;
  let nearest = null;
  let nearestDistance = Infinity;
  let used = 0;
  let stale = 0;

  for (const station of stations || []) {
    const slon = Number(station.lon);
    const slat = Number(station.lat);
    if (!Number.isFinite(slon) || !Number.isFinite(slat)) continue;
    const distance = Math.sqrt((slon - lon) ** 2 + (slat - lat) ** 2);
    if (distance > radiusDeg) continue;
    const age = stationAgeMinutes(station, nowMs);
    if (age != null && age > maxAgeMinutes) {
      stale += 1;
      continue;
    }
    const rain = Number(station.precip_mm);
    if (!Number.isFinite(rain)) continue;
    const weight = 1 / (distance * distance + 0.0025);
    weightSum += weight;
    rainSum += rain * weight;
    used += 1;
    if (distance < nearestDistance) {
      nearestDistance = distance;
      nearest = station;
    }
    const api5 = Number(station.api5_mm);
    if (Number.isFinite(api5)) {
      api5Weighted += api5 * weight;
      api5WeightSum += weight;
    }
    const rain24 = Number(station.rain_24h_mm);
    if (Number.isFinite(rain24)) {
      rain24Weighted += rain24 * weight;
      rain24WeightSum += weight;
    }
    const coverage = Number(station.api5_hours);
    if (Number.isFinite(coverage)) {
      api5Hours = Math.max(api5Hours ?? 0, coverage);
    }
  }

  const rain10 = weightSum > 0 ? rainSum / weightSum : 0;
  return {
    rain_10min_mm: rain10,
    rain_mm_h: rain10 * 6,
    api5_mm: api5WeightSum > 0 ? api5Weighted / api5WeightSum : null,
    rain_24h_mm: rain24WeightSum > 0 ? rain24Weighted / rain24WeightSum : null,
    api5_hours: api5Hours,
    nearest_station: nearest?.id || null,
    nearest_distance_km: Number.isFinite(nearestDistance) ? nearestDistance * 111 : null,
    stations_used: used,
    stale_filtered: stale,
  };
}

/**
 * Apply the kernel to a GeoJSON FeatureCollection. `nowcastAt(lon, lat)` returns
 * a 0–1 cold-cloud probability; it is blended as a bounded intensity proxy, not
 * treated as a rain gauge.
 */
export function applyPilotKernel(features, options = {}) {
  const stations = options.stations || [];
  const nowcastAt = options.nowcastAt || (() => 0);
  const nowcastWeightMmH = Number(options.nowcastWeightMmH) || 20;
  const durationMin = Number(options.durationMin) || 60;
  const maxAgeMinutes = Number(options.maxAgeMinutes) || 60;
  const maxDistanceKm = Number(options.maxDistanceKm) || 80;
  const nowMs = Number(options.nowMs) || Date.now();

  for (const feature of features || []) {
    const coordinates = feature.geometry?.coordinates || [];
    if (coordinates.length < 2) continue;
    const lon = (coordinates[0][0] + coordinates[coordinates.length - 1][0]) / 2;
    const lat = (coordinates[0][1] + coordinates[coordinates.length - 1][1]) / 2;
    const observed = interpolateRain(stations, lon, lat, {
      maxAgeMinutes,
      maxDistanceKm,
      nowMs,
    });
    const pCold = clamp01(nowcastAt(lon, lat));
    const nowcastRain = pCold * nowcastWeightMmH;
    const effectiveRain = Math.max(observed.rain_mm_h, nowcastRain);
    const realApi5 = observed.api5_mm;
    const fallbackApi5 = observed.rain_24h_mm;
    const api5 = Number.isFinite(realApi5)
      ? realApi5
      : Number.isFinite(fallbackApi5)
        ? fallbackApi5
        : null;
    const api5Status = Number.isFinite(realApi5)
      ? "api5"
      : Number.isFinite(fallbackApi5)
        ? "fallback_24h"
        : "insufficient_history";
    const cn = cnAdjusted(feature.properties?.cn, api5);
    const hazard = streetHazard(
      { ...(feature.properties || {}), cn },
      effectiveRain,
      durationMin,
    );
    // Optional 250 m local static susceptibility multiplier: a bounded
    // screening weight (0.70 + 0.30 * susceptibility), not a probability.
    const rawSusceptibility = Number(options.susceptibilityAt?.(lon, lat));
    const susceptibility = Number.isFinite(rawSusceptibility)
      ? clamp01(rawSusceptibility)
      : null;
    const susceptibilityFactor =
      susceptibility == null ? 1 : 0.70 + 0.30 * susceptibility;
    const dynamicRiskBase = Math.round(hazardIndexFromHv(hazard.hv) * susceptibilityFactor);
    feature.properties = {
      ...(feature.properties || {}),
      observed_rain_mm_h: Math.round(observed.rain_mm_h * 10) / 10,
      observed_rain_station: observed.nearest_station,
      stations_used: observed.stations_used,
      stale_filtered: observed.stale_filtered,
      api5_mm: Number.isFinite(api5) ? Math.round(api5 * 10) / 10 : null,
      api5_status: api5Status,
      api5_hours: Number.isFinite(observed.api5_hours) ? observed.api5_hours : null,
      api5_source: api5Status === "api5" ? "5-day archive" : api5Status === "fallback_24h" ? "24 h fallback" : "none",
      cn_ajustado: Math.round(cn * 10) / 10,
      nowcast_p_cold: Math.round(pCold * 100),
      effective_rain_mm_h: Math.round(effectiveRain * 10) / 10,
      depth_m: hazard.depth_m,
      velocity_ms: hazard.velocity_ms,
      hv: hazard.hv,
      susceptibility:
        susceptibility == null ? null : Math.round(susceptibility * 1000) / 1000,
      susceptibility_factor: Math.round(susceptibilityFactor * 1000) / 1000,
      dynamic_risk: Math.min(
        100,
        dynamicRiskBase +
          reportCalibrationBoost(options.reports, lon, lat, options),
      ),
      dynamic_source:
        effectiveRain > 0
          ? observed.rain_mm_h >= nowcastRain
            ? "DMH IDW observed"
            : "GOES/nowcast"
          : "sin señal",
    };
  }
  return features;
}

/**
 * Empirical local boost (0..25 index points) from recent verified or
 * geo-located citizen raudal reports within radiusKm and maxAgeMinutes.
 */
export function reportCalibrationBoost(reports, lon, lat, options = {}) {
  if (!Array.isArray(reports) || !reports.length) return 0;
  const maxAgeMinutes = Number(options.maxAgeMinutes) || 180;
  const maxDistanceKm = Number(options.maxDistanceKm) || 1.5;
  const nowMs = Number(options.nowMs) || Date.now();
  const cosLat = Math.cos((lat * Math.PI) / 180);
  let boost = 0;

  for (const r of reports) {
    const props = r?.properties || r;
    if (props?.hazard !== "raudal") continue;
    const rLon = Number(props.approx_lon ?? r?.geometry?.coordinates?.[0]);
    const rLat = Number(props.approx_lat ?? r?.geometry?.coordinates?.[1]);
    if (!Number.isFinite(rLon) || !Number.isFinite(rLat)) continue;
    const ageMin = stationAgeMinutes(props, nowMs);
    if (ageMin != null && ageMin > maxAgeMinutes) continue;
    const dKm = Math.hypot((rLon - lon) * cosLat, rLat - lat) * 111.32;
    if (dKm > maxDistanceKm) continue;
    const decay = 1 - dKm / maxDistanceKm;
    const severityWeight = props.impassable ? 25 : Number(props.water_depth_cm) >= 30 ? 20 : 12;
    boost = Math.max(boost, Math.round(severityWeight * decay));
  }
  return boost;
}
