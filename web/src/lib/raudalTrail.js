// Client-side 90-minute raudal persistence trail.
//
// A raudal event is short-lived (15-120 min) and the raster forecast can move
// or drop the signal between model cycles. This module keeps the last observed
// signals — gauge-confirmed heavy bursts and moderated citizen raudal reports —
// for 90 min in localStorage so the map can draw them as a ghost trail and the
// mini panel can show what happened recently. It never invents observations:
// only reported/measured values with a valid timestamp are kept.

export const TRAIL_STORAGE_KEY = "ara_raudal_trail_v1";
export const TRAIL_WINDOW_MIN = 90;
export const STATION_BURST_MM_10MIN = 5;

function parseTimestampMs(raw) {
  if (raw == null) return null;
  if (typeof raw === "number" && Number.isFinite(raw)) {
    // Epoch values are usually seconds in upstream feeds; accept ms too.
    const ms = raw < 1e12 ? raw * 1000 : raw;
    return Number.isFinite(ms) ? ms : null;
  }
  let text = String(raw).trim();
  if (!text) return null;
  // Normalize "2026-12-18T19:50:00-0300" to ISO offset "-03:00".
  text = text.replace(/([+-]\d{2})(\d{2})$/, "$1:$2");
  const ms = Date.parse(text);
  return Number.isFinite(ms) ? ms : null;
}

export function stationObservedMs(station) {
  if (!station) return null;
  return (
    parseTimestampMs(station.obs_local) ??
    parseTimestampMs(station.obs_utc) ??
    parseTimestampMs(station.timestamp_utc)
  );
}

export function reportObservedMs(report) {
  if (!report) return null;
  const props = report.properties || report;
  return parseTimestampMs(
    props.timestamp_utc ?? props.timestamp ?? props.created_at ?? report.timestamp_utc
  );
}

/**
 * Accept either a GeoJSON FeatureCollection, an array of Features, or the flat
 * `/api/reports` array and return flat, normalized report objects.
 */
export function normalizeReportsPayload(payload) {
  const rawList = Array.isArray(payload)
    ? payload
    : Array.isArray(payload?.features)
      ? payload.features
      : [];
  return rawList
    .map((item) => {
      if (!item || typeof item !== "object") return null;
      if (item.type === "Feature" || item.geometry) {
        const props = item.properties || {};
        const coords = item.geometry?.coordinates;
        const lon = Number(props.approx_lon ?? coords?.[0]);
        const lat = Number(props.approx_lat ?? coords?.[1]);
        if (!Number.isFinite(lon) || !Number.isFinite(lat)) return { ...props };
        return {
          ...props,
          approx_lon: lon,
          approx_lat: lat,
          id: props.id ?? item.id,
        };
      }
      return { ...item };
    })
    .filter(Boolean);
}

function validWindow(observedMs, nowMs, windowMs) {
  return (
    Number.isFinite(observedMs) &&
    observedMs <= nowMs + 10 * 60 * 1000 &&
    nowMs - observedMs <= windowMs
  );
}

/**
 * Merge current stations + reports with the previous trail. Entries whose
 * observation age exceeds 90 min are dropped; re-observing the same station or
 * report updates the entry in place.
 */
export function buildRaudalTrail({
  stations = [],
  reports = [],
  previous = [],
  nowMs = Date.now(),
  windowMin = TRAIL_WINDOW_MIN,
} = {}) {
  const now = Number(nowMs) || Date.now();
  const windowMs = Math.max(1, Number(windowMin) || TRAIL_WINDOW_MIN) * 60 * 1000;
  const byKey = new Map();

  for (const item of Array.isArray(previous) ? previous : []) {
    if (!item || !item.key) continue;
    const observedMs = Number(item.observed_ms);
    if (!validWindow(observedMs, now, windowMs)) continue;
    byKey.set(item.key, { ...item, observed_ms: observedMs });
  }

  for (const station of Array.isArray(stations) ? stations : []) {
    if (!station) continue;
    const severity = String(station.severity || "");
    if (severity !== "storm" && severity !== "rain") continue;
    const precip = Number(station.precip_mm);
    if (!Number.isFinite(precip) || precip < STATION_BURST_MM_10MIN) continue;
    const lon = Number(station.lon);
    const lat = Number(station.lat);
    if (!Number.isFinite(lon) || !Number.isFinite(lat)) continue;
    const observedMs = stationObservedMs(station);
    if (!validWindow(observedMs, now, windowMs)) continue;
    const key = `station:${station.id || `${lon.toFixed(3)},${lat.toFixed(3)}`}`;
    const previousItem = byKey.get(key);
    if (previousItem && previousItem.observed_ms > observedMs) continue;
    byKey.set(key, {
      key,
      kind: "station",
      id: station.id || "",
      label: station.name || station.id || "Estación",
      source: station.source || "",
      lon,
      lat,
      observed_ms: observedMs,
      value_text: `${precip.toFixed(1)} mm/10 min`,
      detail: `${severity === "storm" ? "Tormenta" : "Lluvia"} observada${
        station.rain_24h_mm != null ? ` · 24 h ${Number(station.rain_24h_mm).toFixed(1)} mm` : ""
      }`,
    });
  }

  for (const report of Array.isArray(reports) ? reports : []) {
    if (!report) continue;
    const hazard = String(report.hazard || "");
    if (hazard !== "raudal") continue;
    const lon = Number(report.approx_lon);
    const lat = Number(report.approx_lat);
    if (!Number.isFinite(lon) || !Number.isFinite(lat)) continue;
    const observedMs = reportObservedMs(report);
    if (!validWindow(observedMs, now, windowMs)) continue;
    const id = report.id || `${lon.toFixed(2)},${lat.toFixed(2)}:${observedMs}`;
    const key = `report:${id}`;
    if (byKey.has(key)) continue;
    const depth = Number(report.water_depth_cm);
    const bits = [report.severity || "reportado"];
    if (Number.isFinite(depth) && depth > 0) bits.push(`${depth} cm`);
    if (report.impassable) bits.push("intransitable");
    byKey.set(key, {
      key,
      kind: "report",
      id,
      label: `Reporte raudal · ${report.locality || report.dept_id || "Paraguay"}`,
      source: "citizen_report",
      lon,
      lat,
      observed_ms: observedMs,
      value_text: bits.join(" · "),
      detail: report.note || "",
    });
  }

  return [...byKey.values()]
    .map((item) => ({
      ...item,
      age_min: Math.max(0, Math.round((now - item.observed_ms) / 60000)),
    }))
    .sort((a, b) => b.observed_ms - a.observed_ms);
}

export function trailToFeatures(trail) {
  return {
    type: "FeatureCollection",
    features: (Array.isArray(trail) ? trail : []).map((item) => ({
      type: "Feature",
      geometry: { type: "Point", coordinates: [item.lon, item.lat] },
      properties: {
        ...item,
        age_min: Number.isFinite(item.age_min) ? item.age_min : 0,
      },
    })),
  };
}

export function loadRaudalTrail() {
  try {
    const raw = globalThis.localStorage?.getItem(TRAIL_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    // Drop anything older than the window at load time; timestamps are
    // re-checked again by buildRaudalTrail.
    return buildRaudalTrail({ previous: parsed, nowMs: Date.now() });
  } catch {
    return [];
  }
}

export function saveRaudalTrail(trail) {
  try {
    globalThis.localStorage?.setItem(
      TRAIL_STORAGE_KEY,
      JSON.stringify(
        (Array.isArray(trail) ? trail : []).map((item) => ({
          key: item.key,
          kind: item.kind,
          id: item.id,
          label: item.label,
          source: item.source,
          lon: item.lon,
          lat: item.lat,
          observed_ms: item.observed_ms,
          value_text: item.value_text,
          detail: item.detail,
        }))
      )
    );
  } catch {
    /* storage can be disabled/full; trail still lives in memory */
  }
}
