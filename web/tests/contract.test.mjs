/**
 * Cross-runtime API contract test.
 *
 * Runs the same assertions against:
 *   - the Cloudflare Pages Function demo fallback (default), and
 *   - a live `clima-server` (set BASE_URL, e.g. http://127.0.0.1:8766).
 *
 * The Rust server is the reference contract. Any key that exists in the Rust
 * struct but not in the Pages fallback (or vice versa) fails here, which keeps
 * the live and static deployments from silently drifting apart.
 *
 * Usage:
 *   node --test web/tests/contract.test.mjs
 *   BASE_URL=http://127.0.0.1:8766 node --test web/tests/contract.test.mjs
 */

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { onRequest } from "../functions/api/[[path]].js";

const BASE_URL = process.env.BASE_URL;
const HERE = path.dirname(fileURLToPath(import.meta.url));
const ALERT_SCHEMA = JSON.parse(
  readFileSync(path.join(HERE, "../../schemas/alert.schema.json"), "utf8")
);

async function call(pathname, init = {}) {
  if (BASE_URL) {
    return fetch(new URL(pathname, BASE_URL), init);
  }
  const request = new Request(new URL(pathname, "https://demo.ara-alert.test"), init);
  const env = {
    ASSETS: {
      fetch: async () => new Response("not found", { status: 404 }),
    },
  };
  return onRequest({ request, env });
}

async function getJson(pathname) {
  const response = await call(pathname);
  assert.equal(response.status, 200, `${pathname} should return 200`);
  const body = await response.json();
  return body;
}

function assertKeys(value, keys, label) {
  assert.ok(value && typeof value === "object" && !Array.isArray(value), `${label} is an object`);
  for (const key of keys) {
    assert.ok(Object.hasOwn(value, key), `${label} missing key: ${key}`);
  }
}

function matchesType(value, type) {
  if (type === "null") return value === null;
  if (type === "array") return Array.isArray(value);
  if (type === "integer") return Number.isInteger(value);
  if (type === "number") return typeof value === "number" && Number.isFinite(value);
  if (type === "object") return value !== null && typeof value === "object" && !Array.isArray(value);
  return typeof value === type;
}

/** Small JSON Schema subset validator (enough for `alert.schema.json`). */
function validate(value, schema, at = "alert") {
  if (schema.type) {
    const types = Array.isArray(schema.type) ? schema.type : [schema.type];
    assert.ok(
      types.some((type) => matchesType(value, type)),
      `${at} expected ${types.join("|")}, got ${JSON.stringify(value)}`
    );
  }
  if (schema.enum) {
    assert.ok(schema.enum.includes(value), `${at} not in enum: ${JSON.stringify(value)}`);
  }
  if (typeof value === "number") {
    if (schema.minimum !== undefined) assert.ok(value >= schema.minimum, `${at} < minimum`);
    if (schema.maximum !== undefined) assert.ok(value <= schema.maximum, `${at} > maximum`);
  }
  if (typeof value === "string") {
    if (schema.maxLength !== undefined) {
      assert.ok(value.length <= schema.maxLength, `${at} exceeds maxLength`);
    }
    if (schema.pattern) {
      assert.match(value, new RegExp(schema.pattern), `${at} does not match pattern`);
    }
  }
  if (Array.isArray(value)) {
    if (schema.minItems !== undefined) {
      assert.ok(value.length >= schema.minItems, `${at} has fewer than minItems`);
    }
    if (schema.items) value.forEach((item, index) => validate(item, schema.items, `${at}[${index}]`));
    return;
  }
  if (value !== null && typeof value === "object") {
    for (const key of schema.required ?? []) {
      assert.ok(Object.hasOwn(value, key), `${at} missing required field: ${key}`);
    }
    const properties = schema.properties ?? {};
    for (const [key, child] of Object.entries(value)) {
      if (properties[key]) {
        validate(child, properties[key], `${at}.${key}`);
      } else if (schema.additionalProperties === false) {
        assert.fail(`${at} has undeclared field: ${key}`);
      }
    }
  }
}

const HEALTH_KEYS = [
  "status",
  "service",
  "runtime",
  "shadow_mode",
  "kill_switch",
  "official_authority",
  "macro_bbox",
  "paraguay_bbox",
  "wake_low_demo_triggered",
  "archive_dir",
  "archive_entries",
  "archive_bytes",
  "archive_last_utc",
];

const SOURCE_KEYS = [
  "id",
  "label",
  "cadence_min",
  "status",
  "last_attempt_utc",
  "last_ok_utc",
  "last_error",
  "last_bytes",
  "snapshots_saved",
];

const STATIONS_KEYS = [
  "updated_utc",
  "n_stations",
  "n_storm_wx",
  "wake_low_triggered",
  "wake_low_status",
  "pressure_network_expected",
  "pressure_network_active",
  "stations",
];

const VERIFICATION_KEYS = [
  "protocol",
  "shadow_mode",
  "targets",
  "live_stations_count",
  "live_storm_reports",
  "wake_low_triggered",
  "wake_low_status",
  "pressure_network_active",
  "pressure_network_expected",
  "archive_entries_recent",
  "citizen_reports_count",
  "shadow_metrics",
];

const ALERT_FEED_KEYS = [
  "schema",
  "product",
  "license",
  "author",
  "official_authority",
  "disclaimer",
  "shadow_mode",
  "generated_utc",
  "data_mode",
  "alerts_count",
  "alerts",
];

const PREVIEW_KEYS = [
  "level",
  "phenomenon",
  "department",
  "eta_window",
  "action_text",
  "headline",
  "disclaimer",
  "shadow_only",
  "would_dispatch",
  "suppressed_reason",
];

const NOTIFICATION_KEYS = [
  "shadow_mode",
  "cap_cell_broadcast_ready",
  "telegram_configured",
  "web_push_vapid_configured",
  "web_push_subscribers_session",
  "push_total",
  "telegram_total",
  "email_configured",
  "email_total",
  "email_confirmed",
  "last_dispatch_utc",
  "tracked_departments",
];

test("health exposes the Rust HealthStatus contract", async () => {
  const health = await getJson("/api/health");
  assertKeys(health, HEALTH_KEYS, "health");
  assert.equal(health.shadow_mode, true);
  assertKeys(health.macro_bbox, ["west", "south", "east", "north"], "macro_bbox");
  assertKeys(health.paraguay_bbox, ["west", "south", "east", "north"], "paraguay_bbox");
});

test("sources expose the Rust SourceStatus contract", async () => {
  const sources = await getJson("/api/sources");
  assert.ok(Array.isArray(sources), "sources is an array");
  for (const source of sources) assertKeys(source, SOURCE_KEYS, "source");
});

test("live stations expose the Rust LiveStationsSnapshot contract", async () => {
  const stations = await getJson("/api/stations/live");
  assertKeys(stations, STATIONS_KEYS, "stations");
  assert.ok(Array.isArray(stations.stations), "stations.stations is an array");
});

test("GLM feed always includes a flash count", async () => {
  const glm = await getJson("/api/goes/glm.json");
  assert.ok(Array.isArray(glm.flashes), "glm.flashes is an array");
  assert.equal(typeof glm.n_flashes, "number");
});

test("GOES/ECMWF artifacts return JSON or an explicit pending payload", async () => {
  for (const pathname of [
    "/api/goes/products.json",
    "/api/goes/numeric.json",
    "/api/goes/motion.json",
    "/api/nwp/ecmwf.json",
  ]) {
    const response = await call(pathname);
    assert.equal(response.status, 200, `${pathname} status`);
    const body = await response.json();
    assert.equal(typeof body.status, "string", `${pathname} status field`);
    if (body.status === "pending") {
      assert.equal(typeof body.note, "string", `${pathname} note`);
    } else {
      assert.ok(
        Object.hasOwn(body, "schema") ||
          Object.hasOwn(body, "product") ||
          Object.hasOwn(body, "frame_utc") ||
          Object.hasOwn(body, "cycle_utc"),
        `${pathname} artifact identity`
      );
    }
  }
});

test("verification summary exposes the Rust contract", async () => {
  const verification = await getJson("/api/verification");
  assertKeys(verification, VERIFICATION_KEYS, "verification");
  assertKeys(
    verification.shadow_metrics,
    ["hits", "misses", "false_alarms", "pod", "far", "csi"],
    "shadow_metrics"
  );
});

test("alerts JSON envelope and every alert match schemas/alert.schema.json", async () => {
  const feed = await getJson("/api/alerts.json");
  assertKeys(feed, ALERT_FEED_KEYS, "alerts feed");
  assert.equal(feed.schema, "https://www.ara-alert.com/schemas/alert.schema.json");
  assert.ok(Array.isArray(feed.alerts), "alerts is an array");
  assert.equal(feed.alerts_count, feed.alerts.length);
  for (const [index, alert] of feed.alerts.entries()) {
    validate(alert, ALERT_SCHEMA, `alerts[${index}]`);
  }
});

test("alert preview exposes the CapAlertPreview contract", async () => {
  const preview = await getJson("/api/alerts/preview");
  assertKeys(preview, PREVIEW_KEYS, "preview");
  assert.equal(typeof preview.shadow_only, "boolean");
  assert.equal(typeof preview.would_dispatch, "boolean");
});

test("CAP feed is a CAP 1.2 envelope", async () => {
  const response = await call("/api/alerts.cap.xml");
  assert.equal(response.status, 200);
  const xml = await response.text();
  assert.match(xml, /^<\?xml version="1\.0" encoding="UTF-8"\?>/);
  assert.match(xml, /<alert xmlns="urn:oasis:names:tc:emergency:cap:1\.2">/);
  assert.match(xml, /<status>(Actual|Test)<\/status>/);
  assert.match(xml, /<info>/);
  assert.match(xml, /<senderName>/);
  assert.match(xml, /NO OFICIAL DMH/);
  assert.match(xml, /<\/alert>\s*$/);
});

test("RSS feed is a valid RSS 2.0 channel", async () => {
  const response = await call("/api/alerts.rss");
  assert.equal(response.status, 200);
  const xml = await response.text();
  assert.match(xml, /<rss version="2\.0">/);
  assert.match(xml, /<channel>/);
  assert.match(xml, /<\/channel>\s*<\/rss>\s*$/);
});

test("archive, archive verification and notification status keep their keys", async () => {
  const archive = await getJson("/api/archive");
  assert.ok(Array.isArray(archive), "archive is an array");

  const verify = await getJson("/api/archive/verify");
  assertKeys(
    verify,
    ["checked", "missing_files", "size_mismatch", "hash_mismatch", "without_hash", "ok"],
    "archive verification"
  );

  const status = await getJson("/api/notifications/status");
  assertKeys(status, NOTIFICATION_KEYS, "notification status");

  const vapid = await getJson("/api/push/vapid-key");
  assertKeys(vapid, ["configured", "public_key", "shadow_mode"], "vapid key");
});

test("reports GET is always a JSON array", async () => {
  const reports = await getJson("/api/reports");
  assert.ok(Array.isArray(reports), "reports is an array");
});

test("mvp payload keeps the map metadata contract", { skip: !BASE_URL }, async () => {
  const mvp = await getJson("/api/mvp_hourly.json");
  assertKeys(
    mvp.meta,
    [
      "product",
      "engine",
      "data_mode",
      "nwp_source",
      "generated_utc",
      "shadow_mode",
      "disclaimer",
      "case_reference",
      "coverage",
      "forecast_hours",
      "grid",
      "py_grid",
    ],
    "mvp.meta"
  );
  for (const key of ["stations", "eta_vectors"]) {
    assert.ok(Array.isArray(mvp[key]), `mvp.${key} is an array`);
  }
  for (const key of ["frames", "py_frames"]) {
    assert.ok(mvp[key] && typeof mvp[key] === "object", `mvp.${key} is an object`);
  }
});

// --- MCP server -----------------------------------------------------------

import { onRequest as mcpOnRequest } from "../functions/mcp.js";

async function mcpRpc(method, params, id = 1) {
  const request = new Request("http://127.0.0.1:9/mcp", {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id, method, params }),
  });
  const env = { ARA_API_ORIGIN: BASE_URL ?? "http://127.0.0.1:9" };
  const response = await mcpOnRequest({ request, env });
  assert.equal(response.status, 200, `MCP ${method} status`);
  const body = await response.json();
  assert.equal(body.jsonrpc, "2.0");
  assert.equal(body.id, id);
  return body.result;
}

async function mcpTool(name, args = {}) {
  const result = await mcpRpc("tools/call", { name, arguments: args });
  assert.ok(Array.isArray(result.content), `${name} content is an array`);
  const text = result.content.find((item) => item.type === "text");
  assert.ok(text, `${name} returns a text content block`);
  return JSON.parse(text.text);
}

test("nowcast artifacts are JSON or an explicit pending state", async () => {
  const paths = [
    "/api/nowcast/inputs",
    "/api/nowcast/deterministic",
    "/api/nowcast/ensemble",
    "/api/nowcast/sectoral",
    "/api/nowcast/live-verification",
    "/api/nowcast/station-verification",
    "/api/nowcast/shadow-status",
    "/api/nowcast/verification",
  ];
  for (const pathname of paths) {
    const response = await call(pathname);
    assert.ok([200, 404].includes(response.status), `${pathname} status`);
    const body = await response.json();
    assert.ok(body && typeof body === "object" && !Array.isArray(body), `${pathname} JSON object`);
    if (response.status === 404) {
      assert.equal(body.status, "pending", `${pathname} pending status`);
    } else {
      assert.ok(
        Object.hasOwn(body, "schema") || Object.hasOwn(body, "status"),
        `${pathname} artifact identity`
      );
    }
  }
});

test("MCP tools/list exposes the public tool surface", async () => {
  const result = await mcpRpc("tools/list");
  const names = result.tools.map((tool) => tool.name).sort();
  assert.deepEqual(names, [
    "get_alerts",
    "get_data_sources",
    "get_health",
    "get_live_station_verification",
    "get_nowcast_hourly",
    "get_nowcast_quality",
    "get_probabilistic_nowcast",
    "get_sectoral_impact",
    "get_system_verification_metrics",
    "get_verification",
    "reverse_geocode",
    "search_places",
  ]);
  for (const tool of result.tools) {
    assert.equal(tool.inputSchema.type, "object");
  }
});

test("MCP get_health proxies the same HealthStatus contract", async () => {
  const health = await mcpTool("get_health");
  assertKeys(health, HEALTH_KEYS, "mcp health");
});

test("MCP get_alerts proxies the same alert envelope", async () => {
  const feed = await mcpTool("get_alerts");
  assertKeys(feed, ALERT_FEED_KEYS, "mcp alerts");
  assert.ok(Array.isArray(feed.alerts), "mcp alerts array");
});

test("MCP get_verification proxies the same verification contract", async () => {
  const verification = await mcpTool("get_verification");
  assertKeys(verification, VERIFICATION_KEYS, "mcp verification");
});

test("MCP nowcast quality returns data_quality or an explicit pending state", async () => {
  const quality = await mcpTool("get_nowcast_quality");
  if (quality.status === "pending") {
    assert.equal(typeof quality.note, "string");
    return;
  }
  assert.equal(typeof quality.data_quality, "object");
  assert.equal(quality.data_quality.status, quality.status);
});

test("MCP probabilistic nowcast stays explicitly uncalibrated", async () => {
  const ensemble = await mcpTool("get_probabilistic_nowcast");
  if (ensemble.status === "pending") {
    assert.equal(typeof ensemble.note, "string");
    return;
  }
  assert.equal(ensemble.uncalibrated, true);
  assert.ok(Array.isArray(ensemble.leads));
});

test("MCP system verification metrics are not a skill claim", async () => {
  const metrics = await mcpTool("get_system_verification_metrics");
  if (metrics.status === "pending") {
    assert.equal(typeof metrics.note, "string");
    return;
  }
  assert.equal(metrics.is_skill_claim, false);
});

test("MCP live station verification is descriptive and not a skill claim", async () => {
  const truth = await mcpTool("get_live_station_verification");
  if (truth.status === "pending") {
    assert.equal(typeof truth.note, "string");
    return;
  }
  assert.equal(truth.descriptive_only, true);
  assert.equal(truth.skill_claim, false);
  assert.ok(Number.isInteger(truth.n_rows));
  assert.ok(["descriptive", "no_truth", "insufficient_data"].includes(truth.status));
});

test("MCP sectoral impacts stay explicitly uncalibrated", async () => {
  const sectoral = await mcpTool("get_sectoral_impact");
  if (sectoral.status === "pending") {
    assert.equal(typeof sectoral.note, "string");
    return;
  }
  assert.equal(sectoral.is_calibrated, false);
  assert.ok(
    sectoral.vulnerability_layer === null || Array.isArray(sectoral.vulnerability_layer)
  );
  assert.ok(Array.isArray(sectoral.leads));
});

test("MCP get_data_sources proxies the same SourceStatus contract", async () => {
  const sources = await mcpTool("get_data_sources");
  assert.ok(Array.isArray(sources), "mcp sources array");
  for (const source of sources) assertKeys(source, SOURCE_KEYS, "mcp source");
});

test("MCP get_nowcast_hourly returns the map contract or an explicit unavailable state", async () => {
  const payload = await mcpTool("get_nowcast_hourly");
  if (payload.available === false) {
    assert.equal(payload.mode, "demo_fallback");
    assert.equal(typeof payload.note, "string");
    return;
  }
  assertKeys(
    payload.meta,
    ["product", "engine", "data_mode", "generated_utc", "shadow_mode", "grid", "py_grid"],
    "mcp nowcast meta"
  );
});

test("MCP search_places keeps its envelope without a network lookup", async () => {
  const result = await mcpTool("search_places", { query: "A" });
  assert.equal(result.query, "A");
  assert.ok(Array.isArray(result.results), "search results array");
  assert.equal(typeof result.disclaimer, "string");
});
