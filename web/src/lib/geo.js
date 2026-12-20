export const LAYER_META = {
  threat: {
    short: "Amenaza",
    full: "Amenaza combinada — máximo de las 5 capas (0–100)",
    cuts: [
      { color: "#4ade80", label: "<30 Bajo", meaning: "Ninguna capa supera el umbral bajo. Sin color = por debajo del umbral." },
      { color: "#facc15", label: "30–54 Moderado", meaning: "Al menos una capa alcanza nivel moderado." },
      { color: "#f97316", label: "55–74 Alto", meaning: "Al menos una capa alcanza nivel alto; revisá cuál." },
      { color: "#ef4444", label: "≥75 Muy alto", meaning: "Al menos una capa alcanza nivel muy alto. Es el máximo de lluvia, convección, viento, granizo y raudal; no es una probabilidad." },
    ],
  },
  rain: {
    short: "Lluvia intensa",
    full: "Lluvia intensa — prob. GEFS ≥15 mm/h (0–100)",
    cuts: [
      { color: "#22d3ee", label: "<30% Baja", meaning: "Probabilidad baja de lluvia ≥15 mm/h. No es lluvia acumulada ni P(≥1 mm/h)." },
      { color: "#0ea5e9", label: "30–54% Moderada", meaning: "Probabilidad moderada de lluvia ≥15 mm/h; revisá la capa de intensidad GFS (mm/h)." },
      { color: "#2563eb", label: "55–74% Alta", meaning: "Probabilidad alta de lluvia ≥15 mm/h; encharcamientos posibles." },
      { color: "#d946ef", label: "≥75% Muy alta", meaning: "Probabilidad muy alta de lluvia ≥15 mm/h. La alerta de lluvia torrencial usa P(≥30 mm/h) y requiere dos disparadores." },
    ],
  },
  rain_rate: {
    short: "Lluvia",
    full: "Lluvia — intensidad GFS (mm/h)",
    cuts: [
      { color: "#22d3ee", label: "0–2 mm/h", meaning: "Lluvia leve." },
      { color: "#0ea5e9", label: "2–10 mm/h", meaning: "Lluvia moderada." },
      { color: "#2563eb", label: "10–25 mm/h", meaning: "Lluvia intensa." },
      { color: "#7c3aed", label: "25–50 mm/h", meaning: "Lluvia muy intensa." },
      { color: "#d946ef", label: "≥50 mm/h", meaning: "Lluvia extrema." },
    ],
  },
  storm: {
    short: "Convección",
    full: "Convección — probabilidad de tormenta organizada (GFS+GOES)",
    cuts: [
      { color: "#fde047", label: "<30% Baja", meaning: "Probabilidad baja de convección organizada." },
      { color: "#facc15", label: "30–54% Media", meaning: "Probabilidad media de tormentas aisladas." },
      { color: "#f97316", label: "55–74% Alta", meaning: "Probabilidad alta de tormenta activa; evitar espacios abiertos." },
      { color: "#ef4444", label: "≥75% Muy alta", meaning: "Probabilidad muy alta de núcleo convectivo severo." },
    ],
  },
  wind_gust: {
    short: "Viento",
    full: "Ráfagas ≥70 km/h — probabilidad",
    cuts: [
      { color: "#2dd4bf", label: "<30% Baja", meaning: "Probabilidad baja de ráfagas ≥70 km/h. No es la velocidad esperada." },
      { color: "#4ade80", label: "30–54% Media", meaning: "Probabilidad media de ráfagas ≥70 km/h." },
      { color: "#f59e0b", label: "55–74% Alta", meaning: "Probabilidad alta de ráfagas ≥70 km/h; asegurar objetos." },
      { color: "#ef4444", label: "≥75% Muy alta", meaning: "Probabilidad muy alta de ráfagas ≥70 km/h; riesgo de árboles y techos." },
    ],
  },
  wind_speed: {
    short: "Viento",
    full: "Viento — ráfaga GFS (km/h)",
    cuts: [
      { color: "#2dd4bf", label: "0–20 km/h", meaning: "Ráfaga débil; sin impacto esperado." },
      { color: "#4ade80", label: "20–40 km/h", meaning: "Ráfaga moderada; mueve objetos sueltos y ramas pequeñas." },
      { color: "#facc15", label: "40–60 km/h", meaning: "Ráfaga fuerte; ramas en movimiento y dificultad para caminar." },
      { color: "#f97316", label: "60–80 km/h", meaning: "Ráfaga dañina; ramas, árboles jóvenes y cortes puntuales." },
      { color: "#e11d48", label: "≥80 km/h", meaning: "Ráfaga muy dañina; árboles, techos y red eléctrica." },
    ],
  },
  storm_cape: {
    short: "Convección",
    full: "Convección — CAPE GFS (J/kg)",
    cuts: [
      { color: "#fde047", label: "<500 J/kg", meaning: "Ambiente estable." },
      { color: "#facc15", label: "500–1500 J/kg", meaning: "Ambiente marginal." },
      { color: "#f97316", label: "1500–3000 J/kg", meaning: "Ambiente favorable." },
      { color: "#ef4444", label: "3000–4500 J/kg", meaning: "Ambiente muy favorable." },
      { color: "#b91c1c", label: "≥4500 J/kg", meaning: "Ambiente extremo." },
    ],
  },
  hail_proxy: {
    short: "Granizo*",
    full: "Granizo — potencial (proxy sin radar)",
    cuts: [
      { color: "#c084fc", label: "<30% Bajo", meaning: "Ambiente desfavorable para granizo." },
      { color: "#a855f7", label: "30–54% Posible", meaning: "Granizo menudo aislado posible en núcleos fuertes." },
      { color: "#e879f9", label: "55–74% Alto", meaning: "Condiciones favorables para granizo; resguardar vehículos." },
      { color: "#f43f5e", label: "≥75% Muy alto", meaning: "Alto potencial de granizo dañino (proxy sin radar Doppler)." },
    ],
  },
  flash_flood: {
    short: "Raudal",
    full: "Raudal urbano — índice de riesgo (proxy)",
    cuts: [
      { color: "#2dd4bf", label: "<30 Tranquilo", meaning: "Sin señal de raudal; drenaje urbano normal." },
      { color: "#facc15", label: "30–54 Prestá atención", meaning: "Precaución: puede acumularse agua en puntos bajos y bocacalles." },
      { color: "#f97316", label: "55–74 Preparate", meaning: "Raudal alto en avenidas y arroyos urbanos; evitá cruces." },
      { color: "#ef4444", label: "≥75 Resguardate", meaning: "Raudal crítico capaz de arrastrar vehículos. No cruces." },
    ],
  },
  raudal_depth: {
    short: "Raudal",
    full: "Raudal — profundidad de calle (m, piloto Mburicaó)",
    cuts: [
      { color: "#2dd4bf", label: "0–0.1 m", meaning: "Calle sin agua o charco." },
      { color: "#facc15", label: "0.1–0.3 m", meaning: "Agua en la calle." },
      { color: "#f97316", label: "0.3–0.5 m", meaning: "Cruce peligroso." },
      { color: "#ef4444", label: "0.5–1.0 m", meaning: "Profundidad alta; no cruzar." },
      { color: "#b91c1c", label: "≥1.0 m", meaning: "Profundidad extrema; peligro." },
    ],
  },
};

/** Accept both JSON arrays (legacy payload) and typed arrays (compact binary). */
export function isNumericArray(value) {
  return Array.isArray(value) || (ArrayBuffer.isView(value) && !(value instanceof DataView));
}

/**
 * Conservative composite: the maximum of the five hazard fields (0–100),
 * over the full active grid (South America in the macro view, Paraguay in the
 * focus view). It is a screening index, not a probability and not a new model
 * output.
 */
export function hazardIndex(frame, grid) {
  if (!frame || !grid) return [];
  const { nx, ny } = grid;
  const cells = nx * ny;
  const fields = [frame.rain, frame.storm, frame.wind_gust, frame.hail_proxy, frame.flash_flood]
    .filter(isNumericArray);
  const out = new Uint8Array(cells);
  for (let i = 0; i < cells; i++) {
    let v = 0;
    for (let k = 0; k < fields.length; k++) {
      const x = fields[k][i];
      if (x > v) v = x;
    }
    // Screening view: hide sub-threshold values so a broad low-level
    // probability does not wash the whole map.
    out[i] = v >= 30 ? v : 0;
  }
  return out;
}

// Sober scientific ramp aligned with WMO / Crameri warning tones:
// <30 transparent, 30–54 ochre, 55–74 terracotta, ≥75 carmine.
// WMO / Meteoalarm standard high-contrast severity palette on dark basemaps
const RAMP = [
  [0,   100, 116, 139,   0],
  [9,   100, 116, 139,   0],
  [10,   74, 222, 128,  70],
  [29,  163, 230,  53, 120],
  [30,  250, 204,  21, 195],
  [54,  250, 204,  21, 210],
  [55,  249, 115,  22, 222],
  [74,  249, 115,  22, 232],
  [75,  239,  68,  68, 240],
  [100, 185,  28,  28, 248],
];

// Keep these coordinates in sync with clima-core::urban_basin_weight.
export const PY_RAUDAL_HOTSPOTS = [
  { id: "R1", name: "Arroyo Mburicaó / Av. España", lon: -57.602, lat: -25.286 },
  { id: "R2", name: "Arroyo Itay / Mme. Lynch", lon: -57.547, lat: -25.276 },
  { id: "R3", name: "Av. Eusebio Ayala / Boggiani", lon: -57.575, lat: -25.308 },
  { id: "R4", name: "Av. Artigas / Costanera", lon: -57.612, lat: -25.271 },
  { id: "R5", name: "Lambaré / Cacique Lambaré", lon: -57.624, lat: -25.344 },
  { id: "R6", name: "San Lorenzo / Mcal. Estigarribia", lon: -57.515, lat: -25.341 },
  { id: "R7", name: "Arroyo Ferreira / Bañado Sur", lon: -57.638, lat: -25.318 },
  { id: "R8", name: "Zanja Morotî / Sajonia", lon: -57.654, lat: -25.287 },
  { id: "R9", name: "Fernando de la Mora / Zona Sur", lon: -57.552, lat: -25.332 },
  { id: "R10", name: "Luque / Av. Gral. Aquino", lon: -57.492, lat: -25.266 },
  { id: "R11", name: "Ñemby / Acceso Sur", lon: -57.545, lat: -25.394 },
  { id: "R12", name: "Mariano Roque Alonso / Ruta 3", lon: -57.532, lat: -25.212 },
  { id: "R13", name: "Villa Elisa / Av. Von Poleski", lon: -57.595, lat: -25.367 },
  { id: "R14", name: "Capiatá / Ruta PY02 Km 20", lon: -57.445, lat: -25.355 },
];

// `Intl.DateTimeFormat` construction is expensive, and the timeline calls these
// helpers once per tick. Reuse one formatter per option set in the browser.
const DTF_CACHE = new Map();
function getDtf(locale, options) {
  const key = `${locale}|${JSON.stringify(options)}`;
  let fmt = DTF_CACHE.get(key);
  if (!fmt) {
    fmt = new Intl.DateTimeFormat(locale, options);
    DTF_CACHE.set(key, fmt);
  }
  return fmt;
}

export function formatAsuncionHour(baseUtcStr, offsetHours) {
  const base = baseUtcStr ? new Date(baseUtcStr) : new Date();
  if (Number.isNaN(base.getTime())) return `+${offsetHours}h`;
  const target = new Date(base.getTime() + offsetHours * 3600 * 1000);
  try {
    return getDtf("es-PY", {
      timeZone: "America/Asuncion",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    }).format(target);
  } catch {
    return `+${offsetHours}h`;
  }
}

/** Time only in Paraguay (e.g. "08:00") for a forecast lead. */
export function formatAsuncionTime(baseUtcStr, offsetHours) {
  const base = baseUtcStr ? new Date(baseUtcStr) : new Date();
  if (Number.isNaN(base.getTime())) return `+${offsetHours}h`;
  const target = new Date(base.getTime() + offsetHours * 3600 * 1000);
  try {
    return getDtf("es-PY", {
      timeZone: "America/Asuncion",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    }).format(target);
  } catch {
    return `+${offsetHours}h`;
  }
}

/** Short date in Paraguay (e.g. "14-dic.") for a forecast lead. */
export function formatAsuncionDate(baseUtcStr, offsetHours) {
  const base = baseUtcStr ? new Date(baseUtcStr) : new Date();
  if (Number.isNaN(base.getTime())) return "";
  const target = new Date(base.getTime() + offsetHours * 3600 * 1000);
  try {
    return getDtf("es-PY", {
      timeZone: "America/Asuncion",
      day: "2-digit",
      month: "short",
    }).format(target);
  } catch {
    return "";
  }
}

/** YYYY-MM-DD key in America/Asuncion for a UTC Date. */
export function asuncionDateKey(date) {
  if (!(date instanceof Date) || Number.isNaN(date.getTime())) return "";
  try {
    const parts = getDtf("en-CA", {
      timeZone: "America/Asuncion",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    }).formatToParts(date);
    const get = (type) => parts.find((p) => p.type === type)?.value ?? "";
    return `${get("year")}-${get("month")}-${get("day")}`;
  } catch {
    return "";
  }
}

/**
 * Effective base timestamp for UI calendar display.
 * When running in `demo_fallback` (static placeholder payload without live NWP),
 * anchors the base to the current hour so the calendar never displays stale dates.
 */
export function effectiveForecastBaseUtc(meta, nowMs = Date.now()) {
  if (meta?.data_mode === "demo_fallback" || !meta?.generated_utc) {
    const d = new Date(nowMs);
    d.setUTCMinutes(0, 0, 0);
    return d.toISOString();
  }
  return meta.generated_utc;
}

/**
 * True when even the farthest forecast lead (`generated_utc + maxHour`)
 * is already in the past relative to `nowMs`.
 */
export function isForecastExpired(meta, forecastHours = [], nowMs = Date.now()) {
  if (!meta?.generated_utc || meta?.data_mode === "demo_fallback") return false;
  const t0 = new Date(meta.generated_utc).getTime();
  if (Number.isNaN(t0)) return false;
  const maxHour = Array.isArray(forecastHours) && forecastHours.length
    ? Math.max(...forecastHours.filter((h) => Number.isFinite(h)))
    : 24;
  return t0 + maxHour * 3600 * 1000 < nowMs;
}

/** Calendar-aware day label in Paraguay ("Hoy (14 dic)", "Mañana (15 dic)", etc.). */
export function formatAsuncionCalendarDay(baseUtcStr, offsetHours, nowMs = Date.now()) {
  const base = baseUtcStr ? new Date(baseUtcStr) : new Date(nowMs);
  if (Number.isNaN(base.getTime())) return "";
  const target = new Date(base.getTime() + offsetHours * 3600 * 1000);
  const shortDate = formatAsuncionDate(base.toISOString(), offsetHours);
  const targetKey = asuncionDateKey(target);
  const todayKey = asuncionDateKey(new Date(nowMs));
  const tomorrowKey = asuncionDateKey(new Date(nowMs + 86400000));
  const yesterdayKey = asuncionDateKey(new Date(nowMs - 86400000));
  if (targetKey && targetKey === todayKey) return `Hoy (${shortDate})`;
  if (targetKey && targetKey === tomorrowKey) return `Mañana (${shortDate})`;
  if (targetKey && targetKey === yesterdayKey) return `Ayer (${shortDate})`;
  return shortDate;
}

/** Date + time in Paraguay (e.g. "13 dic, 15:00") for a forecast lead. */
export function formatAsuncionDateTime(baseUtcStr, offsetHours) {
  const base = baseUtcStr ? new Date(baseUtcStr) : new Date();
  if (Number.isNaN(base.getTime())) return `+${offsetHours}h`;
  const target = new Date(base.getTime() + offsetHours * 3600 * 1000);
  try {
    return getDtf("es-PY", {
      timeZone: "America/Asuncion",
      day: "2-digit",
      month: "short",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    }).format(target);
  } catch {
    return `+${offsetHours}h`;
  }
}

/** UTC model cycle as date + hour (e.g. "13 dic 18Z"). */
export function formatUtcCycle(iso) {
  if (!iso) return "";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  try {
    return `${getDtf("es-PY", {
      timeZone: "UTC",
      day: "2-digit",
      month: "short",
      hour: "2-digit",
      hourCycle: "h23",
    }).format(date)}Z`;
  } catch {
    return "";
  }
}

export function severityColor(prob) {
  if (prob >= 0.75) return "#b83232";
  if (prob >= 0.55) return "#d96b27";
  if (prob >= 0.30) return "#d4a03c";
  return "#528a6b";
}

export function classifyWatchWarning(pick, activeHour) {
  if (!pick) return null;
  const maxVal = Math.max(pick.rain, pick.storm, pick.wind_gust, pick.flash_flood);
  let action = "Sin restricciones especiales. Seguí el pronóstico.";
  if (pick.wind_gust >= 0.65) {
    action = "Asegurá chapas/objetos sueltos y evitá estacionar bajo árboles.";
  } else if (pick.flash_flood >= 0.55) {
    action = "Evitá cruces de arroyos y calles con historial de raudal.";
  } else if (pick.storm >= 0.65 && pick.rain >= 0.55) {
    action = "Buscá techo seguro ante descargas eléctricas y lluvia intensa.";
  } else if (pick.storm >= 0.65) {
    action = "Buscá techo seguro ante posibles tormentas eléctricas (la lluvia fuerte tiene baja probabilidad).";
  } else if (pick.rain >= 0.70) {
    action = "Buscá techo seguro ante lluvia intensa.";
  }

  if (maxVal >= 0.65 && activeHour <= 1) {
    return {
      mode: "warning",
      badge: "AVISO INMEDIATO (0–60 min)",
      color: "#b83232",
      action,
    };
  }
  if (maxVal >= 0.50) {
    return {
      mode: "watch",
      badge: `VIGILANCIA (+${activeHour}h)`,
      color: "#d96b27",
      action,
    };
  }
  return {
    mode: "normal",
    badge: "MONITOREO NORMAL",
    color: "#528a6b",
    action,
  };
}

function interpolateRamp(ramp, val0to100) {
  const v = Math.max(0, Math.min(100, Number(val0to100) || 0));
  for (let i = 0; i < ramp.length - 1; i++) {
    const a = ramp[i], b = ramp[i + 1];
    if (v <= b[0]) {
      const t = (v - a[0]) / Math.max(1e-6, b[0] - a[0]);
      return [
        Math.round(a[1] + (b[1] - a[1]) * t),
        Math.round(a[2] + (b[2] - a[2]) * t),
        Math.round(a[3] + (b[3] - a[3]) * t),
        Math.round(a[4] + (b[4] - a[4]) * t),
      ];
    }
  }
  const last = ramp[ramp.length - 1];
  return [last[1], last[2], last[3], last[4]];
}

// International weather radar precipitation palette (WMO / NEXRAD-inspired)
const RAIN_RAMP = [
  [0,    34, 211, 238,   0],
  [9,    34, 211, 238,   0],
  [10,   34, 211, 238,  95],
  [29,   56, 189, 248, 145],
  [30,   14, 165, 233, 195],
  [54,    2, 132, 199, 210],
  [55,   37,  99, 235, 222],
  [74,   67,  56, 202, 232],
  [75,  217,  70, 239, 240],
  [100, 162,  28, 175, 248],
];

// NWS / WMO convective outlook palette
const STORM_RAMP = [
  [0,   253, 224,  71,   0],
  [9,   253, 224,  71,   0],
  [10,  253, 224,  71,  88],
  [29,  250, 204,  21, 138],
  [30,  250, 204,  21, 195],
  [54,  245, 158,  11, 210],
  [55,  249, 115,  22, 222],
  [74,  234,  88,  12, 232],
  [75,  239,  68,  68, 240],
  [100, 185,  28,  28, 248],
];

// Beaufort / international wind speed palette
const WIND_RAMP = [
  [0,    45, 212, 191,   0],
  [9,    45, 212, 191,   0],
  [10,   45, 212, 191,  90],
  [29,   74, 222, 128, 140],
  [30,   74, 222, 128, 195],
  [54,  250, 204,  21, 210],
  [55,  245, 158,  11, 222],
  [74,  249, 115,  22, 232],
  [75,  239,  68,  68, 240],
  [100, 225,  29,  72, 248],
];

// International radar hail palette (purple -> magenta -> hot pink)
const HAIL_RAMP = [
  [0,   192, 132, 252,   0],
  [9,   192, 132, 252,   0],
  [10,  192, 132, 252,  95],
  [29,  168,  85, 247, 145],
  [30,  168,  85, 247, 195],
  [54,  147,  51, 234, 210],
  [55,  232, 121, 249, 222],
  [74,  217,  70, 239, 232],
  [75,  244,  63,  94, 240],
  [100, 225,  29,  72, 248],
];

// International hydrological flood / flash-flood palette
const RAUDAL_RAMP = [
  [0,    45, 212, 191,   0],
  [9,    45, 212, 191,   0],
  [10,   45, 212, 191,  90],
  [29,   52, 211, 153, 140],
  [30,  250, 204,  21, 195],
  [54,  250, 204,  21, 210],
  [55,  249, 115,  22, 222],
  [74,  234,  88,  12, 232],
  [75,  239,  68,  68, 240],
  [100, 185,  28,  28, 248],
];

function sampleRamp(val0to100, layer = "threat") {
  if (layer === "rain" || layer === "rain_rate") return interpolateRamp(RAIN_RAMP, val0to100);
  if (layer === "storm" || layer === "storm_cape") return interpolateRamp(STORM_RAMP, val0to100);
  if (layer === "wind_gust") return interpolateRamp(WIND_RAMP, val0to100);
  if (layer === "hail_proxy") return interpolateRamp(HAIL_RAMP, val0to100);
  if (layer === "flash_flood" || layer === "raudal_depth") return interpolateRamp(RAUDAL_RAMP, val0to100);
  return interpolateRamp(RAMP, val0to100);
}

// High-contrast international Beaufort-inspired wind speed ramp (km/h)
const SPEED_RAMP = [
  [0,    45, 212, 191,   0],
  [1,    45, 212, 191, 115],
  [20,   74, 222, 128, 180],
  [40,  250, 204,  21, 205],
  [60,  249, 115,  22, 228],
  [80,  239,  68,  68, 240],
  [120, 225,  29,  72, 248],
];

function sampleSpeedRamp(kmh) {
  const v = Math.max(0, Math.min(120, Number(kmh) || 0));
  for (let i = 0; i < SPEED_RAMP.length - 1; i++) {
    const a = SPEED_RAMP[i], b = SPEED_RAMP[i + 1];
    if (v <= b[0]) {
      const t = (v - a[0]) / Math.max(1e-6, b[0] - a[0]);
      return [
        Math.round(a[1] + (b[1] - a[1]) * t),
        Math.round(a[2] + (b[2] - a[2]) * t),
        Math.round(a[3] + (b[3] - a[3]) * t),
        Math.round(a[4] + (b[4] - a[4]) * t),
      ];
    }
  }
  return [255, 255, 200, 245];
}

const SEVERITY_LEVELS = [10, 40, 65, 85, 100];
const SEVERITY_RAMP = [
  [0,    74, 222, 128,   0],
  [1,    74, 222, 128, 110],
  [30,  250, 204,  21, 195],
  [55,  249, 115,  22, 220],
  [75,  239,  68,  68, 238],
  [100, 185,  28,  28, 248],
];
export const RAIN_THRESHOLDS = [2, 10, 25, 50];
export const CAPE_THRESHOLDS = [500, 1500, 3000, 4500];

/** Map a physical field to the shared 0-100 severity index. */
export function severityArray(values, thresholds) {
  if (!isNumericArray(values)) return [];
  const out = new Uint8Array(values.length);
  for (let i = 0; i < values.length; i++) {
    const value = values[i];
    if (!Number.isFinite(value)) continue;
    let bin = 0;
    while (bin < thresholds.length && value >= thresholds[bin]) bin += 1;
    out[i] = SEVERITY_LEVELS[bin] ?? 0;
  }
  return out;
}

function sampleSeverityRamp(index) {
  const v = Math.max(0, Math.min(100, Number(index) || 0));
  for (let i = 0; i < SEVERITY_RAMP.length - 1; i++) {
    const a = SEVERITY_RAMP[i], b = SEVERITY_RAMP[i + 1];
    if (v <= b[0]) {
      const t = (v - a[0]) / Math.max(1e-6, b[0] - a[0]);
      return [
        Math.round(a[1] + (b[1] - a[1]) * t),
        Math.round(a[2] + (b[2] - a[2]) * t),
        Math.round(a[3] + (b[3] - a[3]) * t),
        Math.round(a[4] + (b[4] - a[4]) * t),
      ];
    }
  }
  return [185, 28, 28, 245];
}

function mercatorY(latDeg) {
  const rad = (latDeg * Math.PI) / 180;
  return Math.log(Math.tan(Math.PI / 4 + rad / 2));
}

function invMercatorY(y) {
  return ((2 * Math.atan(Math.exp(y)) - Math.PI / 2) * 180) / Math.PI;
}

const offscreen = typeof document !== "undefined" ? document.createElement("canvas") : null;

// Precomputed RGBA lookup tables (one per render mode/layer). Rendering a grid
// used to allocate an array and walk the ramp for every output pixel; sampling
// a 256-entry table is allocation-free and several times faster on scrub.
const RAMP_LUTS = new Map();
function getRampLut(mode, layer) {
  const key = `${mode || "hazard"}|${layer || "threat"}`;
  let entry = RAMP_LUTS.get(key);
  if (entry) return entry;
  const maxVal = mode === "speed" ? 120 : 100;
  const lut = new Uint8Array(256 * 4);
  for (let i = 0; i < 256; i++) {
    const value = (i / 255) * maxVal;
    const [r, g, b, a] =
      mode === "speed"
        ? sampleSpeedRamp(value)
        : mode === "severity" && (!layer || layer === "threat")
          ? sampleSeverityRamp(value)
          : sampleRamp(value, layer);
    const o = i * 4;
    lut[o] = r;
    lut[o + 1] = g;
    lut[o + 2] = b;
    lut[o + 3] = a;
  }
  entry = { lut, maxVal, scale: 255 / maxVal };
  RAMP_LUTS.set(key, entry);
  return entry;
}

// Bilinear sampling coordinates and edge feathering only depend on the grid
// and output canvas size. Cache them so scrubbing does not recompute Mercator
// projections and divisions for every pixel of every frame.
const GRID_MAPPINGS = new Map();
function getGridMapping(grid, outW, outH) {
  const key = `${grid.nx}x${grid.ny}:${grid.bbox.join(",")}:${outW}x${outH}`;
  let mapping = GRID_MAPPINGS.get(key);
  if (mapping) return mapping;
  const { bbox, nx, ny } = grid;
  const [, s, , n] = bbox;
  const yNorth = mercatorY(n);
  const ySouth = mercatorY(s);
  const feather = Math.max(6, Math.round(Math.min(outW, outH) * 0.04));
  const x0 = new Uint16Array(outW);
  const x1 = new Uint16Array(outW);
  const tx = new Float32Array(outW);
  const edgeX = new Float32Array(outW);
  for (let ix = 0; ix < outW; ix++) {
    const fx = (ix / (outW - 1)) * (nx - 1);
    const xa = Math.max(0, Math.min(nx - 1, Math.floor(fx)));
    x0[ix] = xa;
    x1[ix] = Math.min(nx - 1, xa + 1);
    tx[ix] = fx - xa;
    edgeX[ix] = Math.min(1, ix / feather, (outW - 1 - ix) / feather);
  }
  const y0 = new Uint16Array(outH);
  const y1 = new Uint16Array(outH);
  const ty = new Float32Array(outH);
  const edgeY = new Float32Array(outH);
  for (let iy = 0; iy < outH; iy++) {
    const my = yNorth - (iy / (outH - 1)) * (yNorth - ySouth);
    const lat = invMercatorY(my);
    const fy = ((n - lat) / (n - s)) * (ny - 1);
    const ya = Math.max(0, Math.min(ny - 1, Math.floor(fy)));
    y0[iy] = ya;
    y1[iy] = Math.min(ny - 1, ya + 1);
    ty[iy] = fy - ya;
    edgeY[iy] = Math.min(1, iy / feather, (outH - 1 - iy) / feather);
  }
  mapping = { x0, x1, tx, edgeX, y0, y1, ty, edgeY };
  if (GRID_MAPPINGS.size > 12) GRID_MAPPINGS.clear();
  GRID_MAPPINGS.set(key, mapping);
  return mapping;
}

const IMAGE_DATA_CACHE = new WeakMap();

export function renderGridToCanvas(targetCanvas, values, grid, options = {}) {
  const ctx = targetCanvas?.getContext?.("2d");
  if (!targetCanvas || !ctx || !grid || !isNumericArray(values)) return false;
  const fullField = options.fullField === true;
  const { nx, ny } = grid;

  // 2x bilinear upsampling in both X and Mercator-projected Y for smooth fields
  const scale = 2;
  const outW = nx * scale;
  const outH = ny * scale;
  if (targetCanvas.width !== outW) targetCanvas.width = outW;
  if (targetCanvas.height !== outH) targetCanvas.height = outH;

  let cached = IMAGE_DATA_CACHE.get(targetCanvas);
  if (!cached || cached.width !== outW || cached.height !== outH) {
    cached = { imageData: ctx.createImageData(outW, outH), width: outW, height: outH };
    IMAGE_DATA_CACHE.set(targetCanvas, cached);
  }
  const img = cached.imageData;
  const d = img.data;
  const mapping = getGridMapping(grid, outW, outH);
  const { x0, x1, tx, edgeX, y0, y1, ty, edgeY } = mapping;
  const { lut, maxVal, scale: lutScale } = getRampLut(options.mode, options.layer);

  for (let iy = 0; iy < outH; iy++) {
    const row0 = y0[iy] * nx;
    const row1 = y1[iy] * nx;
    const wy = ty[iy];
    const wy0 = 1 - wy;
    const ey = edgeY[iy];
    const outRow = iy * outW;
    for (let ix = 0; ix < outW; ix++) {
      const xa = x0[ix];
      const xb = x1[ix];
      const wx = tx[ix];
      const v00 = values[row0 + xa] ?? 0;
      const v10 = values[row0 + xb] ?? 0;
      const v01 = values[row1 + xa] ?? 0;
      const v11 = values[row1 + xb] ?? 0;
      const top = v00 * (1 - wx) + v10 * wx;
      const bot = v01 * (1 - wx) + v11 * wx;
      const val = top * wy0 + bot * wy;
      let idx = 0;
      if (val > 0) {
        idx = val >= maxVal ? 255 : Math.round(val * lutScale);
      }
      const lo = idx << 2;
      let alpha = lut[lo + 3];
      if (fullField && val > 0 && alpha < 42) alpha = 42;
      const ex = edgeX[ix];
      const edge = ex < ey ? ex : ey;
      const o = (outRow + ix) << 2;
      d[o] = lut[lo];
      d[o + 1] = lut[lo + 1];
      d[o + 2] = lut[lo + 2];
      d[o + 3] = Math.round(alpha * edge);
    }
  }
  ctx.putImageData(img, 0, 0);
  return true;
}

export function renderGridToDataUrl(values, grid, options = {}) {
  if (!renderGridToCanvas(offscreen, values, grid, options)) return "";
  return offscreen.toDataURL("image/png");
}

export function getBestGridForPoint(mvpData, hour, lon, lat) {
  if (!mvpData?.meta) return { grid: null, frame: null };
  const pyGrid = mvpData.meta.py_grid;
  const pyFrame = mvpData.py_frames?.[String(hour)] ?? null;
  if (pyGrid && pyFrame) {
    const [w, s, e, n] = pyGrid.bbox;
    if (lon >= w && lon <= e && lat >= s && lat <= n) {
      return { grid: pyGrid, frame: pyFrame };
    }
  }
  return { grid: mvpData.meta.grid, frame: mvpData.frames?.[String(hour)] ?? null };
}

export function getRenderGridForDomain(mvpData, hour, domain) {
  if (!mvpData?.meta) return { grid: null, frame: null };
  if (domain === "focus_py" && mvpData.meta.py_grid) {
    return {
      grid: mvpData.meta.py_grid,
      frame: mvpData.py_frames?.[String(hour)] ?? null,
    };
  }
  return {
    grid: mvpData.meta.grid,
    frame: mvpData.frames?.[String(hour)] ?? null,
  };
}

/**
 * Decode the compact binary frame served by `/api/mvp_hourly/frame/:hour`.
 * Layout: 10-byte header ("ARAF", version, nx, ny, flags) followed by seven
 * u8 hazard arrays (rain, storm, wind_gust, hail_proxy, flash_flood,
 * rain_any, rain_torrential), five u16 LE physical arrays (rain_mmh x100,
 * gust_kmh x10, sallj_kmh x10, qnh_hpa x10, cape_jkg x1) and one u8 flag
 * array (sallj_flag). Returns null if the payload is malformed.
 */
export function decodeFrameBinary(buffer, grid) {
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  if (bytes.length < 10) return null;
  const magic = String.fromCharCode(bytes[0], bytes[1], bytes[2], bytes[3]);
  const version = bytes[4];
  const nx = bytes[5] | (bytes[6] << 8);
  const ny = bytes[7] | (bytes[8] << 8);
  if (magic !== "ARAF" || version !== 1) return null;
  if (grid && (nx !== grid.nx || ny !== grid.ny)) return null;
  const cells = nx * ny;
  const hazardNames = [
    "rain",
    "storm",
    "wind_gust",
    "hail_proxy",
    "flash_flood",
    "rain_any",
    "rain_torrential",
  ];
  const expected = 10 + cells * (7 + 5 * 2 + 1);
  if (bytes.length < expected) return null;
  const frame = { polygons: [] };
  let offset = 10;
  for (const name of hazardNames) {
    // Typed arrays avoid hundreds of thousands of boxed JS values per frame
    // and bypass Svelte's deep state proxy, keeping decode and scrub smooth.
    frame[name] = bytes.slice(offset, offset + cells);
    offset += cells;
  }
  const u16Names = ["rain_mmh", "gust_kmh", "sallj_kmh", "qnh_hpa", "cape_jkg"];
  const scales = [100, 10, 10, 10, 1];
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  for (let k = 0; k < u16Names.length; k += 1) {
    const arr = new Float32Array(cells);
    const scale = scales[k];
    for (let i = 0; i < cells; i += 1) {
      arr[i] = view.getUint16(offset + i * 2, true) / scale;
    }
    frame[u16Names[k]] = arr;
    offset += cells * 2;
  }
  frame.sallj_flag = bytes.slice(offset, offset + cells);
  return frame;
}

export function sampleGridValue(values, grid, lon, lat) {
  return samplePhysicalValue(values, grid, lon, lat) / 100.0;
}

export function samplePhysicalValue(values, grid, lon, lat) {
  if (!values || !grid) return 0;
  const { bbox, nx, ny } = grid;
  const [w, s, e, n] = bbox;
  if (lon < w || lon > e || lat < s || lat > n) return 0;

  const fx = ((lon - w) / (e - w)) * (nx - 1);
  const fy = ((n - lat) / (n - s)) * (ny - 1);
  const x0 = Math.floor(fx), y0 = Math.floor(fy);
  const x1 = Math.min(nx - 1, x0 + 1), y1 = Math.min(ny - 1, y0 + 1);
  const tx = fx - x0, ty = fy - y0;

  const v00 = values[y0 * nx + x0] ?? 0;
  const v10 = values[y0 * nx + x1] ?? 0;
  const v01 = values[y1 * nx + x0] ?? 0;
  const v11 = values[y1 * nx + x1] ?? 0;

  return (v00 * (1 - tx) + v10 * tx) * (1 - ty) + (v01 * (1 - tx) + v11 * tx) * ty;
}

/**
 * Bilinear sample that returns null when the four neighbouring cells have no
 * finite value. Used by the short-range nowcast, whose target grid carries
 * nulls outside the observed satellite window; a null must not be rendered as
 * 0 °C or 0% probability.
 */
export function samplePhysicalValueOptional(values, grid, lon, lat) {
  if (!values || !grid) return null;
  const { bbox, nx, ny } = grid;
  const [w, s, e, n] = bbox;
  if (lon < w || lon > e || lat < s || lat > n) return null;

  const fx = ((lon - w) / (e - w)) * (nx - 1);
  const fy = ((n - lat) / (n - s)) * (ny - 1);
  const x0 = Math.floor(fx), y0 = Math.floor(fy);
  const x1 = Math.min(nx - 1, x0 + 1), y1 = Math.min(ny - 1, y0 + 1);
  const tx = fx - x0, ty = fy - y0;

  const cells = [
    [values[y0 * nx + x0], (1 - tx) * (1 - ty)],
    [values[y0 * nx + x1], tx * (1 - ty)],
    [values[y1 * nx + x0], (1 - tx) * ty],
    [values[y1 * nx + x1], tx * ty],
  ].filter(([v, wgt]) => Number.isFinite(v) && wgt > 0);
  if (!cells.length) return null;
  const totalW = cells.reduce((sum, [, wgt]) => sum + wgt, 0);
  if (totalW <= 0) return null;
  return cells.reduce((sum, [v, wgt]) => sum + v * wgt, 0) / totalW;
}

/**
 * Marching-squares contour lines for a gridded field.
 *
 * @param {number[]} values Row-major field on `grid`.
 * @param {{bbox: number[], nx: number, ny: number}} grid
 * @param {Array<{thr: number, label?: string, color?: string, width?: number}>} levels
 * @returns {object} GeoJSON FeatureCollection of LineStrings. Every feature
 *   carries `thr`, `label`, `color`, `width` and `level` so MapLibre can style
 *   and label the line without a second lookup. Non-finite cells count as 0.
 */
export function extractContours(values, grid, levels) {
  const { bbox, nx, ny } = grid || {};
  if (!isNumericArray(values) || !nx || !ny || values.length !== nx * ny) {
    return {
      lines: { type: "FeatureCollection", features: [] },
      labels: { type: "FeatureCollection", features: [] },
    };
  }
  const [w, s, e, n] = bbox;
  const dlon = (e - w) / (nx - 1);
  const dlat = (n - s) / (ny - 1);
  let vals = values;
  for (let i = 0; i < values.length; i++) {
    if (!Number.isFinite(values[i])) {
      const clean = new Float32Array(values.length);
      for (let j = 0; j < values.length; j++) {
        const v = values[j];
        clean[j] = Number.isFinite(v) ? v : 0;
      }
      vals = clean;
      break;
    }
  }
  const table = {
    1: [[3, 2]], 2: [[2, 1]], 3: [[3, 1]], 4: [[0, 1]],
    5: [[3, 0], [2, 1]], 6: [[0, 2]], 7: [[3, 0]], 8: [[0, 3]],
    9: [[0, 2]], 10: [[0, 1], [2, 3]], 11: [[0, 1]], 12: [[1, 3]],
    13: [[1, 2]], 14: [[2, 3]],
  };

  const lines = [];
  const labels = [];
  for (const level of levels || []) {
    const thr = Number(level.thr);
    if (!Number.isFinite(thr)) continue;
    const props = {
      thr,
      label: level.label ?? String(thr),
      color: level.color ?? "#facc15",
      width: level.width ?? 1.4,
      level: String(thr),
    };
    let segIndex = 0;
    for (let iy = 0; iy < ny - 1; iy++) {
      const lat0 = n - iy * dlat;
      const lat1 = n - (iy + 1) * dlat;
      for (let ix = 0; ix < nx - 1; ix++) {
        const lon0 = w + ix * dlon;
        const lon1 = w + (ix + 1) * dlon;
        const tl = vals[iy * nx + ix];
        const tr = vals[iy * nx + ix + 1];
        const br = vals[(iy + 1) * nx + ix + 1];
        const bl = vals[(iy + 1) * nx + ix];
        const mask =
          (tl >= thr ? 8 : 0) |
          (tr >= thr ? 4 : 0) |
          (br >= thr ? 2 : 0) |
          (bl >= thr ? 1 : 0);
        if (mask === 0 || mask === 15) continue;

        const interp = (v1, v2, p1, p2) => {
          const dv = v2 - v1;
          const tt = Math.abs(dv) < 1e-6 ? 0.5 : (thr - v1) / dv;
          return p1 + Math.max(0, Math.min(1, tt)) * (p2 - p1);
        };
        const edgePt = (edge) => {
          if (edge === 0) return [interp(tl, tr, lon0, lon1), lat0];
          if (edge === 1) return [lon1, interp(tr, br, lat0, lat1)];
          if (edge === 2) return [interp(bl, br, lon0, lon1), lat1];
          return [lon0, interp(tl, bl, lat0, lat1)];
        };
        for (const [e1, e2] of table[mask] || []) {
          const p1 = edgePt(e1);
          const p2 = edgePt(e2);
          lines.push({
            type: "Feature",
            properties: { ...props, kind: "line" },
            geometry: { type: "LineString", coordinates: [p1, p2] },
          });
          // Line placement cannot label one-cell marching-squares segments
          // (each is shorter than the text). Add sparse point anchors every
          // 24 segments so the numeric label has somewhere to sit.
          segIndex += 1;
          if (segIndex % 24 === 0) {
            let rotation =
              (Math.atan2(p2[1] - p1[1], p2[0] - p1[0]) * 180) / Math.PI;
            // Keep labels readable: never upside down.
            if (rotation > 90) rotation -= 180;
            if (rotation < -90) rotation += 180;
            labels.push({
              type: "Feature",
              properties: {
                ...props,
                kind: "label",
                rotation,
              },
              geometry: {
                type: "Point",
                coordinates: [(p1[0] + p2[0]) / 2, (p1[1] + p2[1]) / 2],
              },
            });
          }
        }
      }
    }
  }
  return {
    lines: { type: "FeatureCollection", features: lines },
    labels: { type: "FeatureCollection", features: labels },
  };
}

/** Alert contours for the 0–100 threat index (existing line contract). */
export function extractThreatContoursGeoJSON(values, grid) {
  return extractContours(values, grid, [
    { thr: 60, label: "60", color: "#facc15", width: 2.2 },
    { thr: 75, label: "75", color: "#f97316", width: 2.6 },
  ]).lines;
}

export function haversineKm(lon1, lat1, lon2, lat2) {
  const rad = Math.PI / 180;
  const dLat = (lat2 - lat1) * rad;
  const dLon = (lon2 - lon1) * rad;
  const a =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(lat1 * rad) * Math.cos(lat2 * rad) * Math.sin(dLon / 2) ** 2;
  return 6371 * 2 * Math.atan2(Math.sqrt(a), Math.sqrt(1 - a));
}

export function nearestStation(stations, lon, lat, maxKm = 80) {
  if (!Array.isArray(stations) || !stations.length) return null;
  let best = null;
  let bestDist = Infinity;
  for (const st of stations) {
    const sLat = Number(st?.lat);
    const sLon = Number(st?.lon);
    if (!Number.isFinite(sLat) || !Number.isFinite(sLon)) continue;
    const d = haversineKm(lon, lat, sLon, sLat);
    if (d < bestDist) {
      bestDist = d;
      best = st;
    }
  }
  return best && bestDist <= maxKm ? { station: best, distKm: bestDist } : null;
}

export function nearbyReports(reports, lon, lat, maxKm = 15) {
  if (!Array.isArray(reports) || !reports.length) return [];
  const hits = [];
  for (const r of reports) {
    const rLat = Number(r?.approx_lat);
    const rLon = Number(r?.approx_lon);
    if (!Number.isFinite(rLat) || !Number.isFinite(rLon)) continue;
    const d = haversineKm(lon, lat, rLon, rLat);
    if (d <= maxKm) hits.push({ report: r, distKm: d });
  }
  hits.sort((a, b) => a.distKm - b.distKm);
  return hits;
}

const COMPASS_ES = ["N", "NE", "E", "SE", "S", "SO", "O", "NO"];
export function compassDirection(deg) {
  if (!Number.isFinite(deg)) return null;
  const norm = ((deg % 360) + 360) % 360;
  return COMPASS_ES[Math.round(norm / 45) % 8];
}
