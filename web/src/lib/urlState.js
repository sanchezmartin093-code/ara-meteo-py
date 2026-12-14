/**
 * Shareable view state in the URL.
 *
 * The map view (hazard layer, layer sub-mode, domain and forecast hour) is
 * mirrored into the query string so a link such as
 * `/?layer=flash_flood&mode=risk&domain=focus_py&h=6` reopens exactly the same
 * picture. Only the view selection is shared: no coordinates, no camera and no
 * user location ever leave the browser through the URL.
 *
 * The module is intentionally dependency-free and side-effect free, so the
 * validation rules can be unit-tested without a DOM.
 */

/** Hazard layers accepted by `?layer=`. */
export const VIEW_LAYERS = ["threat", "rain", "storm", "wind_gust", "hail_proxy", "flash_flood"];

/**
 * Sub-mode of each layer. `threat` and `hail_proxy` have a single rendering,
 * so they never carry a `mode` parameter.
 */
export const LAYER_MODES = {
  rain: ["rate", "prob"],
  storm: ["cape", "prob"],
  wind_gust: ["speed", "prob"],
  flash_flood: ["risk", "depth"],
};

/** Default sub-mode per layer, mirroring the App component defaults. */
export const LAYER_DEFAULT_MODES = {
  rain: "rate",
  storm: "cape",
  wind_gust: "speed",
  flash_flood: "risk",
};

/** Domains accepted by `?domain=`. */
export const VIEW_DOMAINS = ["macro_sa", "focus_py"];

const EMPTY_STATE = { layer: null, mode: null, h: null, domain: null, dept: null };

function safeLocationSearch() {
  if (typeof window === "undefined") return "";
  return window.location?.search ?? "";
}

function validMode(layer, mode) {
  const allowed = LAYER_MODES[layer];
  return Array.isArray(allowed) && allowed.includes(mode) ? mode : null;
}

/**
 * Read and validate the shared view state from a query string.
 *
 * @param {string} [search] Query string with or without the leading `?`.
 *   Defaults to the current location when running in a browser.
 * @returns {{ layer: string|null, mode: string|null, h: number|null, domain: string|null }}
 *   Only valid values are returned; anything unknown or out of range is `null`.
 *   `h` is a raw forecast lead in hours: it is NOT checked against
 *   `meta.forecast_hours` here, because that list is only known once the data
 *   payload has loaded.
 */
export function readViewState(search = safeLocationSearch()) {
  /** @type {{ layer: string|null, mode: string|null, h: number|null, domain: string|null }} */
  const out = { ...EMPTY_STATE };
  let params;
  try {
    params = new URLSearchParams(search ?? "");
  } catch {
    return out;
  }

  const layer = (params.get("layer") ?? "").trim();
  if (VIEW_LAYERS.includes(layer)) out.layer = layer;

  // A sub-mode only means something together with the layer it belongs to.
  const mode = (params.get("mode") ?? "").trim();
  if (out.layer) out.mode = validMode(out.layer, mode);

  // An integer lead in hours. The 384 h (16 day) ceiling only rejects
  // nonsense; the caller still matches it against `meta.forecast_hours`.
  const h = (params.get("h") ?? "").trim();
  if (/^-?\d+$/.test(h)) {
    const lead = Number.parseInt(h, 10);
    if (lead >= 0 && lead <= 384) out.h = lead;
  }

  const domain = (params.get("domain") ?? "").trim();
  if (VIEW_DOMAINS.includes(domain)) out.domain = domain;

  const dept = (params.get("dept") ?? "").trim().toUpperCase();
  if (/^[A-Z]{2,4}$/.test(dept)) out.dept = dept;

  return out;
}

/**
 * Write the current view state into the URL, keeping any foreign parameter
 * (`dept`, UTM tags, etc.) untouched.
 *
 * @param {{ layer?: string|null, mode?: string|null, h?: number|null, domain?: string|null }} state
 * @param {{ replace?: boolean }} [options] `replace` (default) rewrites the
 *   current history entry so scrubbing does not pollute the back button.
 * @returns {string} The resulting URL (empty string outside a browser).
 */
export function writeViewState(state = {}, { replace = true } = {}) {
  if (typeof window === "undefined" || !window.location) return "";
  const url = new URL(window.location.href);
  const params = url.searchParams;

  const layer = VIEW_LAYERS.includes(state.layer) ? state.layer : null;
  setOrDelete(params, "layer", layer);
  setOrDelete(params, "mode", layer ? validMode(layer, state.mode) : null);

  const h = Number.isInteger(state.h) && state.h >= 0 ? String(state.h) : null;
  setOrDelete(params, "h", h);

  setOrDelete(params, "domain", VIEW_DOMAINS.includes(state.domain) ? state.domain : null);

  const next = `${url.pathname}${params.toString() ? `?${params.toString()}` : ""}${url.hash}`;
  const history = window.history;
  try {
    if (replace) history.replaceState(history.state, "", next);
    else history.pushState(history.state, "", next);
  } catch {
    /* Sandboxed iframes and some file:// contexts refuse history writes. */
  }
  return next;
}

function setOrDelete(params, key, value) {
  if (value == null || value === "") params.delete(key);
  else params.set(key, String(value));
}
