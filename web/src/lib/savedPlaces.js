// Saved places shared by the bulletin, the alert settings and the map HUD.
// Privacy: only department ids and user labels are stored; never coordinates.
import { PY_DEPARTMENTS } from "./departments.js";

const PLACES_KEY = "ara_saved_places_v1";
const ACTIVE_KEY = "ara_active_place_v1";
const MAX_PLACES = 3;

function readJson(key, fallback) {
  try {
    const raw = localStorage.getItem(key);
    return raw ? JSON.parse(raw) : fallback;
  } catch {
    return fallback;
  }
}

function writeJson(key, value) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* private mode */
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("ara-places-changed"));
  }
}

function deptById(id) {
  return PY_DEPARTMENTS.find((d) => d.id === id) || null;
}

function normalize(place) {
  const dept = deptById(place?.deptId) || PY_DEPARTMENTS[1];
  return {
    id: String(place?.id || crypto.randomUUID?.() || `place-${Date.now()}`),
    label: String(place?.label || dept.name).slice(0, 40),
    deptId: dept.id,
  };
}

export function listPlaces() {
  const raw = readJson(PLACES_KEY, []);
  if (!Array.isArray(raw)) return [];
  return raw.map(normalize).slice(0, MAX_PLACES);
}

export function savePlace(place) {
  const next = normalize(place);
  const current = listPlaces();
  const existing = current.findIndex(
    (p) => p.id === next.id || p.label.toLowerCase() === next.label.toLowerCase(),
  );
  if (existing >= 0) current[existing] = next;
  else current.unshift(next);
  const trimmed = current.slice(0, MAX_PLACES);
  writeJson(PLACES_KEY, trimmed);
  setActivePlace(next.id);
  return trimmed;
}

export function removePlace(id) {
  const remaining = listPlaces().filter((p) => p.id !== id);
  writeJson(PLACES_KEY, remaining);
  if (activePlace()?.id === id) setActivePlace(remaining[0]?.id || null);
  return remaining;
}

export function activePlace() {
  const places = listPlaces();
  if (!places.length) return null;
  const id = (() => {
    try {
      return localStorage.getItem(ACTIVE_KEY);
    } catch {
      return null;
    }
  })();
  return places.find((p) => p.id === id) || places[0];
}

export function setActivePlace(id) {
  try {
    if (id) localStorage.setItem(ACTIVE_KEY, id);
    else localStorage.removeItem(ACTIVE_KEY);
  } catch {
    /* private mode */
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("ara-places-changed"));
  }
}

// Backwards compatibility: the old modals stored a single department.
export function migrateLegacyPlaces() {
  if (listPlaces().length) return listPlaces();
  let deptId = null;
  try {
    deptId = localStorage.getItem("ara_pinned_dept") || localStorage.getItem("ara_alert_dept");
  } catch {
    /* private mode */
  }
  if (!deptId) return [];
  const dept = deptById(deptId);
  if (!dept) return [];
  return savePlace({ id: "mi-zona", label: dept.name, deptId: dept.id });
}

export function nearestDepartment(lon, lat) {
  let best = PY_DEPARTMENTS[1];
  let bestDist = Infinity;
  for (const dept of PY_DEPARTMENTS) {
    const dx = (dept.lon - lon) * Math.cos((lat * Math.PI) / 180);
    const dy = dept.lat - lat;
    const d = dx * dx + dy * dy;
    if (d < bestDist) {
      bestDist = d;
      best = dept;
    }
  }
  return best;
}
