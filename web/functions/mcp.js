/**
 * Ára Alert — MCP server (Streamable HTTP, stateless).
 *
 * Exposes the public Ára Alert data surface to agent clients (Claude, ChatGPT
 * connectors, Cursor, custom A2A orchestrators) over JSON-RPC 2.0 at /mcp.
 *
 * Design notes:
 * - Stateless: no sessions, no SSE. Every POST is an independent exchange.
 * - Tools proxy the same JSON the public REST API already serves, so an agent
 *   sees exactly what a browser sees.
 * - If `ARA_API_ORIGIN` is configured the Rust API answers; otherwise the
 *   Pages deployment returns explicit shadow-mode demo data.
 * - Shadow mode is always declared. Ára Alert never issues official warnings.
 */

const PROTOCOL_VERSION = "2025-06-18";
const SERVER_INFO = { name: "ara-alert", title: "Ára Alert", version: "0.2.0" };

const CORS_HEADERS = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "GET, POST, OPTIONS",
  "access-control-allow-headers": "content-type, authorization, mcp-protocol-version",
  "access-control-max-age": "86400",
};

const DISCLAIMER =
  "Experimental shadow-mode nowcasting. NOT an official DMH-DINAC warning. " +
  "Official authority: Dirección de Meteorología e Hidrología (DMH-DINAC), Paraguay.";

const TOOLS = [
  {
    name: "get_alerts",
    title: "Current alerts",
    description:
      "Current alert state for Paraguay in shadow mode. Returns shadow_mode, official authority, disclaimer and the alerts array.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_health",
    title: "Service health",
    description: "Service health, shadow mode and kill-switch status.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_nowcast_hourly",
    title: "Hourly nowcast grid",
    description:
      "Hourly hazard grid (rain, storm, wind, hail proxy, flash flood) over Paraguay and South America. May be unavailable in the static demo deployment.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_verification",
    title: "Verification metrics",
    description: "Verification targets, shadow metrics and data freshness.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_nowcast_quality",
    title: "Nowcast quality",
    description:
      "Multisensor QC state: per-sensor freshness, sensor_mask, quality_flags and data_quality. May be pending in the static demo deployment.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_probabilistic_nowcast",
    title: "Probabilistic nowcast prototype",
    description:
      "Uncalibrated 0-60 min motion-perturbation ensemble with p10/p50/p90 and cold-cloud exceedance. It is NOT a calibrated probability and does not issue alerts.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_system_verification_metrics",
    title: "Nowcast verification metrics",
    description:
      "CRPS, Brier, reliability and rank histogram for the short-range ensemble, with explicit small-sample caveats.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_live_station_verification",
    title: "Live station verification",
    description:
      "Descriptive ASOS/METAR gust truth matched to the latest live snapshot. Row-level counts and observed maximum; no POD/FAR/Brier and no skill claim.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_sectoral_impact",
    title: "Sectoral impact matrix",
    description:
      "Conservative sector levels for urban drainage/raudales, power grid, mobility and outdoor safety. Expert-defined and uncalibrated; vulnerability is a static OSM proxy and may be absent.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "get_data_sources",
    title: "Data sources",
    description: "Active and archived upstream data sources (GOES-19, GFS, METAR, EMAs, OMBG).",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "search_places",
    title: "Search places",
    description: "Search Paraguayan cities, districts and barrios by name.",
    inputSchema: {
      type: "object",
      properties: {
        query: { type: "string", minLength: 1, maxLength: 120, description: "Place name, e.g. 'San Lorenzo'." },
        limit: { type: "integer", minimum: 1, maximum: 20, default: 5 },
      },
      required: ["query"],
      additionalProperties: false,
    },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  {
    name: "reverse_geocode",
    title: "Reverse geocode",
    description: "Resolve latitude/longitude to a Paraguayan place label.",
    inputSchema: {
      type: "object",
      properties: {
        lat: { type: "number", minimum: -90, maximum: 90 },
        lon: { type: "number", minimum: -180, maximum: 180 },
      },
      required: ["lat", "lon"],
      additionalProperties: false,
    },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
];

const json = (data, status = 200) =>
  new Response(JSON.stringify(data), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
      ...CORS_HEADERS,
    },
  });

function rpcResult(id, result) {
  return { jsonrpc: "2.0", id, result };
}

function rpcError(id, code, message, data) {
  const error = { code, message };
  if (data !== undefined) error.data = data;
  return { jsonrpc: "2.0", id: id ?? null, error };
}

function textContent(value) {
  return {
    content: [
      {
        type: "text",
        text: typeof value === "string" ? value : JSON.stringify(value, null, 2),
      },
    ],
    isError: false,
  };
}

function errorContent(message) {
  return { content: [{ type: "text", text: message }], isError: true };
}

const DEMO_ALERTS = (now) => ({
  schema: "https://www.ara-alert.com/schemas/alert.schema.json",
  product: "Ára Alert (www.ara-alert.com)",
  license: "Code AGPL-3.0-or-later; case archive CC BY 4.0",
  author: "Martín Sánchez",
  official_authority: "DMH-DINAC (Paraguay)",
  disclaimer: DISCLAIMER,
  shadow_mode: true,
  generated_utc: now.toISOString(),
  data_mode: "demo_fallback",
  alerts_count: 0,
  alerts: [],
});

function demoPayload(tool, now) {
  if (tool === "get_alerts") return DEMO_ALERTS(now);
  if (tool === "get_health")
    return {
      status: "ok",
      service: "ara-alert-mvp",
      runtime: "cloudflare-pages-demo",
      shadow_mode: true,
      kill_switch: false,
      official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
      macro_bbox: { west: -82.0, south: -56.0, east: -34.0, north: 13.0 },
      paraguay_bbox: { west: -63.5, south: -28.5, east: -53.5, north: -19.0 },
      wake_low_demo_triggered: false,
      archive_dir: "demo",
      archive_entries: 0,
      archive_bytes: 0,
      archive_last_utc: null,
      mode: "demo_fallback",
      radar: "out_of_service",
      generated_utc: now.toISOString(),
      checks: { app: "ok", api: "demo", feeds: "ok", archive: "demo" },
    };
  if (tool === "get_verification")
    return {
      protocol: "VERIFICATION_PROTOCOL.md (protocol written; SAP freeze and pre-registration pending)",
      shadow_mode: true,
      targets: {
        pod_min: 0.6,
        far_max: 0.3,
        lead_time_min: { organised_mcs: 60, wake_low: 45, isolated_cell: 30 },
      },
      live_stations_count: 0,
      live_storm_reports: 0,
      wake_low_triggered: false,
      wake_low_status: "insufficient_data",
      pressure_network_active: 0,
      pressure_network_expected: 0,
      archive_entries_recent: 0,
      citizen_reports_count: 0,
      shadow_metrics: {
        hits: 0,
        misses: 0,
        false_alarms: 0,
        sample_size: 0,
        descriptive_only: true,
        pod: null,
        far: null,
        csi: null,
        note: "demo_fallback",
      },
    };
  if (tool === "get_nowcast_quality")
    return {
      schema: "ara-alert/nowcast-inputs/v1",
      status: "pending",
      mode: "demo_fallback",
      data_quality: null,
      note: "Nowcast quality requires the API server (ARA_API_ORIGIN).",
      shadow_mode: true,
      official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
    };
  if (tool === "get_probabilistic_nowcast")
    return {
      schema: "ara-alert/short-range-ensemble/v1",
      status: "pending",
      mode: "demo_fallback",
      uncalibrated: true,
      members: [],
      leads: [],
      note: "Probabilistic nowcast requires the API server (ARA_API_ORIGIN).",
      shadow_mode: true,
      official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
    };
  if (tool === "get_system_verification_metrics")
    return {
      schema: "ara-alert/ensemble-verification/v1",
      status: "pending",
      mode: "demo_fallback",
      is_skill_claim: false,
      n_cases: 0,
      note: "Ensemble verification requires the API server (ARA_API_ORIGIN).",
      shadow_mode: true,
      official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
    };
  if (tool === "get_live_station_verification")
    return {
      schema: "ara-alert/live-station-verification/v1",
      status: "pending",
      mode: "demo_fallback",
      skill_claim: false,
      n_rows: 0,
      note: "Live station verification requires the API server (ARA_API_ORIGIN).",
      shadow_mode: true,
      official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
    };
  if (tool === "get_sectoral_impact")
    return {
      schema: "ara-alert/sectoral-impacts/v1",
      status: "pending",
      mode: "demo_fallback",
      is_calibrated: false,
      vulnerability_layer: null,
      leads: [],
      note: "Sectoral impacts require the API server (ARA_API_ORIGIN).",
      shadow_mode: true,
      official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
    };
  if (tool === "get_data_sources")
    return [
      { id: "dmh_emas", label: "DMH EMAs (Paraguay)", cadence_min: 10, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "metar", label: "METAR / SPECI", cadence_min: 30, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "ombg_una", label: "OMBG UNA", cadence_min: 10, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "goes19", label: "GOES-19 ABI/GLM", cadence_min: 10, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "nwp_gfs", label: "NOAA GFS 0.25°", cadence_min: 360, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
    ];
  return null;
}

async function apiGet(context, path) {
  const { request, env } = context;
  const url = new URL(request.url);
  const base = env.ARA_API_ORIGIN || url.origin;
  const target = new URL(path, base);
  const response = await fetch(target.toString(), {
    headers: { accept: "application/json" },
    cf: { cacheTtl: 60 },
  });
  const body = await response.text();
  if (!response.ok && response.status !== 404) {
    throw new Error(`upstream ${response.status}: ${body.slice(0, 200)}`);
  }
  try {
    return { ok: response.ok, status: response.status, data: JSON.parse(body) };
  } catch {
    return { ok: response.ok, status: response.status, data: body };
  }
}

async function callTool(context, name, args) {
  const now = new Date();
  const demo = demoPayload(name, now);

  try {
    if (name === "get_alerts") {
      const r = await apiGet(context, "/api/alerts.json");
      return textContent(r.data);
    }
    if (name === "get_health") {
      const r = await apiGet(context, "/api/health");
      return textContent(r.data);
    }
    if (name === "get_verification") {
      const r = await apiGet(context, "/api/verification");
      return textContent(r.data);
    }
    if (name === "get_nowcast_quality") {
      const r = await apiGet(context, "/api/nowcast/inputs");
      return textContent(r.data);
    }
    if (name === "get_probabilistic_nowcast") {
      const r = await apiGet(context, "/api/nowcast/ensemble");
      return textContent(r.data);
    }
    if (name === "get_system_verification_metrics") {
      const r = await apiGet(context, "/api/nowcast/verification");
      return textContent(r.data);
    }
    if (name === "get_live_station_verification") {
      const r = await apiGet(context, "/api/nowcast/live-verification");
      return textContent(r.data);
    }
    if (name === "get_sectoral_impact") {
      const r = await apiGet(context, "/api/nowcast/sectoral");
      return textContent(r.data);
    }
    if (name === "get_data_sources") {
      const r = await apiGet(context, "/api/sources");
      return textContent(r.data);
    }
    if (name === "get_nowcast_hourly") {
      const r = await apiGet(context, "/api/mvp_hourly.json");
      if (!r.ok) {
        return textContent({
          available: false,
          mode: "demo_fallback",
          note: "Hourly nowcast grid is not published in this deployment.",
          disclaimer: DISCLAIMER,
        });
      }
      return textContent(r.data);
    }
    if (name === "search_places") {
      const query = String(args?.query ?? "").trim();
      if (!query) return errorContent("Missing required argument: query");
      const r = await apiGet(context, `/api/search?q=${encodeURIComponent(query)}`);
      const rows = Array.isArray(r.data) ? r.data.slice(0, Number(args?.limit) || 5) : r.data ?? [];
      return textContent({ query, results: rows, disclaimer: DISCLAIMER });
    }
    if (name === "reverse_geocode") {
      const lat = Number(args?.lat);
      const lon = Number(args?.lon);
      if (!Number.isFinite(lat) || !Number.isFinite(lon)) {
        return errorContent("lat and lon must be finite numbers");
      }
      const r = await apiGet(context, `/api/reverse?lat=${lat}&lon=${lon}`);
      return textContent(r.data);
    }
  } catch (error) {
    if (demo !== null) {
      if (Array.isArray(demo)) return textContent(demo);
      return textContent({ ...demo, upstream_error: String(error.message || error) });
    }
    if (name === "get_nowcast_hourly") {
      return textContent({
        available: false,
        mode: "demo_fallback",
        note: "Hourly nowcast grid is not published in this deployment.",
        upstream_error: String(error.message || error),
        disclaimer: DISCLAIMER,
      });
    }
    if (name === "search_places") {
      return textContent({
        query: String(args?.query ?? ""),
        results: [],
        available: false,
        mode: "demo_fallback",
        note: "Place search requires the Ára Alert API origin.",
        disclaimer: DISCLAIMER,
      });
    }
    if (name === "reverse_geocode") {
      return textContent({
        label: null,
        available: false,
        mode: "demo_fallback",
        note: "Reverse geocoding requires the Ára Alert API origin.",
        disclaimer: DISCLAIMER,
      });
    }
    return errorContent(`Ára Alert API unavailable: ${String(error.message || error)}`);
  }

  return errorContent(`Unknown tool: ${name}`);
}

async function handleRpc(context, message) {
  if (!message || typeof message !== "object" || message.jsonrpc !== "2.0") {
    return rpcError(message?.id, -32600, "Invalid Request");
  }
  const { id, method, params } = message;
  const isNotification = id === undefined || id === null;

  switch (method) {
    case "initialize":
      return rpcResult(id, {
        protocolVersion: PROTOCOL_VERSION,
        capabilities: { tools: { listChanged: false } },
        serverInfo: SERVER_INFO,
        instructions:
          "Ára Alert serves experimental nowcasting data for Paraguay in shadow mode. " +
          "Always disclose that it is NOT an official DMH-DINAC service, cite https://www.ara-alert.com/, " +
          "and never present its output as an official warning.",
      });
    case "notifications/initialized":
    case "notifications/cancelled":
      return null;
    case "ping":
      return rpcResult(id, {});
    case "tools/list":
      return rpcResult(id, { tools: TOOLS });
    case "tools/call": {
      const name = params?.name;
      if (!TOOLS.some((tool) => tool.name === name)) {
        return rpcError(id, -32602, `Unknown tool: ${name}`);
      }
      const result = await callTool(context, name, params?.arguments ?? {});
      return rpcResult(id, result);
    }
    case "resources/list":
      return rpcResult(id, { resources: [] });
    case "prompts/list":
      return rpcResult(id, { prompts: [] });
    default:
      if (isNotification) return null;
      return rpcError(id, -32601, `Method not found: ${method}`);
  }
}

export async function onRequest(context) {
  const { request } = context;

  if (request.method === "OPTIONS") {
    return new Response(null, { status: 204, headers: CORS_HEADERS });
  }

  if (request.method === "GET" || request.method === "HEAD") {
    return new Response(
      JSON.stringify({
        protocol: "mcp",
        transport: "streamable-http",
        endpoint: "https://www.ara-alert.com/mcp",
        method: "POST",
        manifest: "https://www.ara-alert.com/.well-known/mcp.json",
        documentation: "https://www.ara-alert.com/agentes/",
        disclaimer: DISCLAIMER,
      }),
      {
        status: 200,
        headers: {
          "content-type": "application/json; charset=utf-8",
          "cache-control": "public, max-age=3600",
          ...CORS_HEADERS,
        },
      },
    );
  }

  if (request.method !== "POST") {
    return new Response("Method Not Allowed", {
      status: 405,
      headers: { allow: "GET, HEAD, POST, OPTIONS", ...CORS_HEADERS },
    });
  }

  let payload;
  try {
    payload = await request.json();
  } catch {
    return json(rpcError(null, -32700, "Parse error"));
  }

  if (Array.isArray(payload)) {
    if (payload.length === 0) return json(rpcError(null, -32600, "Invalid Request"));
    const replies = (await Promise.all(payload.map((m) => handleRpc(context, m)))).filter(Boolean);
    if (replies.length === 0) return new Response(null, { status: 202, headers: CORS_HEADERS });
    return json(replies);
  }

  const reply = await handleRpc(context, payload);
  if (reply === null) return new Response(null, { status: 202, headers: CORS_HEADERS });
  return json(reply);
}
