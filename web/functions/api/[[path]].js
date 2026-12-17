/**
 * Cloudflare Pages Function for /api/*
 *
 * If `ARA_API_ORIGIN` is configured, every /api/* request is proxied to the Rust
 * `clima-server` (live GFS/GOES/feeds). Without it, the function serves valid
 * demo/shadow responses so the public Pages deployment has no 404s and the
 * CAP/RSS/JSON feeds remain machine-readable.
 */

const CORS_HEADERS = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "GET, HEAD, POST, OPTIONS",
  "access-control-allow-headers": "content-type, authorization, mcp-protocol-version",
  "access-control-max-age": "86400",
};

const DISCOVERY_LINK =
  '</openapi.json>; rel="service-desc"; type="application/vnd.oai.openapi+json", ' +
  '</.well-known/api-catalog>; rel="api-catalog"; type="application/linkset+json"';

const EDGE_CACHE_RULES = [
  { test: (p) => p === "/api/mvp_hourly.json", ttl: 300, swr: 600 },
  { test: (p) => p === "/api/mvp_hourly.meta.json", ttl: 300, swr: 600 },
  { test: (p) => p.startsWith("/api/mvp_hourly/frame/"), ttl: 300, swr: 600 },
  { test: (p) => p === "/api/goes/products.json", ttl: 60, swr: 120 },
  { test: (p) => p === "/api/goes/glm.json", ttl: 30, swr: 60 },
  { test: (p) => p === "/api/goes/c13.png", ttl: 60, swr: 120 },
  { test: (p) => p === "/api/goes/frames.json", ttl: 60, swr: 120 },
  { test: (p) => p.startsWith("/api/goes/frames/"), ttl: 1800, swr: 3600 },
];

const JSON_HEADERS = {
  "content-type": "application/json; charset=utf-8",
  "cache-control": "public, max-age=300",
  link: DISCOVERY_LINK,
  ...CORS_HEADERS,
};

const json = (data, status = 200, extra = {}) =>
  new Response(JSON.stringify(data), { status, headers: { ...JSON_HEADERS, ...extra } });

async function demoField(env) {
  try {
    const response = await fetch(new URL("/api/alerts.json", env.ARA_API_ORIGIN));
    if (!response.ok) return false;
    const data = await response.json();
    return data?.data_mode === "demo_fallback";
  } catch {
    return false;
  }
}

const text = (body, contentType, status = 200) =>
  new Response(body, {
    status,
    headers: {
      "content-type": contentType,
      "cache-control": "public, max-age=300",
      link: DISCOVERY_LINK,
      ...CORS_HEADERS,
    },
  });

const xmlEscape = (s) =>
  String(s)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");

function capXml(now) {
  const sent = now.toISOString().replace(/\.\d{3}Z$/, "+00:00");
  return `<?xml version="1.0" encoding="UTF-8"?>
<alert xmlns="urn:oasis:names:tc:emergency:cap:1.2">
  <identifier>ara-alert-feed-demo-${now.getTime()}</identifier>
  <sender>alerts@ara-alert.com</sender>
  <sent>${xmlEscape(sent)}</sent>
  <status>Test</status>
  <msgType>Alert</msgType>
  <scope>Public</scope>
  <note>Experimental shadow-mode nowcasting by Ara Alert (Martin Sanchez). NOT an official DMH warning.</note>
  <info>
    <language>es-PY</language>
    <category>Met</category>
    <event>Monitoreo Meteorologico</event>
    <urgency>Future</urgency>
    <severity>Minor</severity>
    <certainty>Possible</certainty>
    <effective>${xmlEscape(sent)}</effective>
    <onset>${xmlEscape(sent)}</onset>
    <senderName>Ara Alert (Experimental - NO OFICIAL DMH)</senderName>
    <headline>Sin alertas activas sobre umbral en Paraguay</headline>
    <description>Demo estatica de Pages. Autoridad oficial: DMH-DINAC. Configura ARA_API_ORIGIN para datos en vivo.</description>
    <instruction>Seguí los avisos oficiales de la DMH-DINAC.</instruction>
    <web>https://www.ara-alert.com</web>
    <area><areaDesc>Paraguay</areaDesc></area>
  </info>
</alert>`;
}

function rssXml(now, site) {
  const date = now.toUTCString();
  return `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Ara Alert - Alertas (shadow mode)</title>
    <link>${xmlEscape(site)}</link>
    <description>Feed experimental de alertas. NO OFICIAL DMH-DINAC.</description>
    <language>es-PY</language>
    <lastBuildDate>${date}</lastBuildDate>
    <item>
      <title>Sin alertas activas (demo)</title>
      <link>${xmlEscape(site)}</link>
      <guid isPermaLink="false">ara-alert-demo-${now.getTime()}</guid>
      <description>Demo estatica de Pages. Autoridad oficial: DMH-DINAC.</description>
      <pubDate>${date}</pubDate>
    </item>
  </channel>
</rss>`;
}

function alertsJson(now) {
  return {
    schema: "https://www.ara-alert.com/schemas/alert.schema.json",
    product: "Ara Alert (www.ara-alert.com)",
    license: "Code AGPL-3.0-or-later; case archive CC BY 4.0",
    author: "Martin Sanchez",
    official_authority: "DMH-DINAC (Paraguay)",
    disclaimer: "Experimental shadow-mode feed. NOT an official DMH warning.",
    shadow_mode: true,
    generated_utc: now.toISOString(),
    data_mode: "demo_fallback",
    alerts_count: 0,
    alerts: [],
    public_feeds_withheld: true,
    withheld_reason: "shadow_mode: public alert feeds are withheld until the public-alert gate (G2/G3) is passed",
  };
}

async function demo(request, url, env) {
  const path = url.pathname;
  const now = new Date();
  const site = "https://www.ara-alert.com";

  if (path === "/api/mvp_hourly.json") {
    try {
      const asset = await env.ASSETS.fetch(new URL("/data/mvp_hourly.json", url));
      if (asset.ok) return asset;
    } catch { /* no asset binding */ }
    return json({ error: "demo_data_missing" }, 503);
  }
  if (path === "/api/mvp_hourly.meta.json" || path.startsWith("/api/mvp_hourly/frame/")) {
    return json({ status: "pending", note: "Compact live endpoints require the API server; use /api/mvp_hourly.json in demo mode." }, 404);
  }
  if (path === "/api/mvp_hourly/point.json") {
    return json({ status: "pending", note: "Point series requires the API server in demo mode." }, 404);
  }

  if (path === "/api/health") {
    return json({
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
    });
  }

  if (path === "/api/sources") {
    return json([
      { id: "dmh_emas", label: "DMH EMAs (Paraguay)", cadence_min: 10, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "metar", label: "METAR / SPECI", cadence_min: 30, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "ombg_una", label: "OMBG UNA", cadence_min: 10, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "goes19", label: "GOES-19 ABI/GLM", cadence_min: 10, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
      { id: "nwp_gfs", label: "NOAA GFS 0.25°", cadence_min: 360, status: "archive", last_attempt_utc: null, last_ok_utc: null, last_error: null, last_bytes: 0, snapshots_saved: 0 },
    ]);
  }

  if (path === "/api/stations/live") {
    return json({
      updated_utc: "",
      n_stations: 0,
      n_storm_wx: 0,
      wake_low_triggered: false,
      wake_low_status: "insufficient_data",
      pressure_network_expected: 0,
      pressure_network_active: 0,
      stations: [],
    });
  }
  if (path.startsWith("/api/nowcast/")) {
    return json(
      {
        status: "pending",
        mode: "demo_fallback",
        artifact: path.split("/").pop(),
        note: "Nowcast artifacts require the API server (ARA_API_ORIGIN).",
        shadow_mode: true,
        official_authority: "DMH-DINAC Paraguay (experimental, non-official)",
      },
      404
    );
  }
  if (path === "/api/goes/glm.json") return json({ flashes: [], n_flashes: 0 });
  if (path === "/api/goes/c13.png") return new Response("Not available in demo mode", { status: 404 });
  if (path === "/api/goes/frames.json") return json({ frames: [], count: 0, cadence_min: 10 });
  if (path === "/api/goes/products.json") {
    return json({ status: "pending", note: "No quantitative GOES products yet." });
  }
  if (path === "/api/goes/numeric.json") {
    return json({ status: "pending", note: "No quantitative GOES numeric grid yet." });
  }
  if (path === "/api/goes/motion.json") {
    return json({ status: "pending", note: "No optical-flow motion artifact yet." });
  }
  if (path === "/api/nwp/ecmwf.json") {
    return json({ status: "pending", note: "No ECMWF Open Data artifact yet." });
  }

  if (path === "/api/verification") {
    return json({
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
    });
  }

  if (path === "/api/verification/report") {
    try {
      const asset = await env.ASSETS.fetch(new URL("/data/verification_report.json", url));
      if (asset.ok) return asset;
    } catch { /* no asset binding */ }
    return json({ status: "pending", note: "No verification report published yet." }, 404);
  }

  if (path === "/api/alerts.json") return json(alertsJson(now), 200, { "cache-control": "no-store" });
  if (path === "/api/alerts.rss") return text(rssXml(now, site), "application/rss+xml; charset=utf-8");
  if (path === "/api/alerts.cap.xml") return text(capXml(now), "application/cap+xml; charset=utf-8");
  if (path === "/api/alerts/preview") {
    return json({
      level: "ninguno",
      phenomenon: "Sin alerta activa",
      department: "Central",
      eta_window: "+0h · Ahora",
      action_text: "Seguí los avisos oficiales de DMH-DINAC.",
      headline: "Sin alerta activa (demo)",
      disclaimer: "NO OFICIAL — La autoridad competente en Paraguay es la DMH-DINAC.",
      shadow_only: true,
      would_dispatch: false,
      suppressed_reason: "demo_fallback",
      alerts: [],
      shadow_mode: true,
      data_mode: "demo_fallback",
    });
  }
  if (path === "/api/alerts/subscribe" && request.method === "POST") {
    return json({ ok: false, note: "Demo mode: subscriptions require the API server." }, 503);
  }
  if (path === "/api/alerts/email/subscribe" && request.method === "POST") {
    return json(
      {
        ok: false,
        error: "email_not_configured",
        note: "Demo mode: el canal de correo requiere el servidor API.",
      },
      503
    );
  }
  if (path === "/api/alerts/email/confirm" || path === "/api/alerts/email/unsubscribe") {
    return text(
      "<!doctype html><html lang=\"es-PY\"><meta charset=\"utf-8\"><title>Ára Alert</title><body style=\"background:#0b0f17;color:#e2e8f0;font-family:system-ui;padding:24px;\"><h1>Ára Alert</h1><p>Este enlace requiere el servidor API en producción.</p><a href=\"/\" style=\"color:#38bdf8;\">Volver al mapa</a></body></html>",
      "text/html; charset=utf-8",
      503
    );
  }

  if (path === "/api/notifications/status") {
    return json({
      shadow_mode: true,
      cap_cell_broadcast_ready: true,
      telegram_configured: false,
      web_push_vapid_configured: false,
      web_push_subscribers_session: 0,
      push_total: 0,
      telegram_total: 0,
      email_configured: false,
      email_total: 0,
      email_confirmed: 0,
      last_dispatch_utc: null,
      tracked_departments: {},
    });
  }

  if (path === "/api/reports") {
    if (request.method === "GET") return json([]);
    return json({ ok: false, note: "Demo mode: reports require the API server." }, 503);
  }

  if (path === "/api/reverse") return json({ label: "", cached: true });
  if (path === "/api/search") return json([]);
  if (path === "/api/push/vapid-key") return json({ configured: false, public_key: null, shadow_mode: true });
  if (path === "/api/archive") return json([]);
  if (path === "/api/archive/verify") {
    return json({ checked: 0, missing_files: 0, size_mismatch: 0, hash_mismatch: 0, without_hash: 0, ok: true, note: "demo_fallback" });
  }

  return json({ error: "not_available", mode: "demo_fallback" }, 404);
}

export async function onRequest(context) {
  const { request, env } = context;
  const url = new URL(request.url);

  if (request.method === "OPTIONS") {
    return new Response(null, { status: 204, headers: CORS_HEADERS });
  }

  // Proxy to the Rust API when configured (live GFS/GOES/CAP/RSS/JSON).
  if (env.ARA_API_ORIGIN) {
    const targetPath = url.pathname === "/api/health" ? "/health" : url.pathname;
    const target = new URL(targetPath + url.search, env.ARA_API_ORIGIN);
    const headers = new Headers(request.headers);
    headers.delete("host");
    headers.delete("content-length");
    // Preserve the original client address across the Pages Function ->
    // Cloudflare Tunnel subrequest so per-IP limits see real clients instead
    // of the edge worker address.
    const clientIp =
      request.headers.get("cf-connecting-ip") || request.headers.get("x-real-ip");
    if (clientIp) {
      headers.set("x-forwarded-for", clientIp);
      headers.set("x-real-ip", clientIp);
      headers.set("x-ara-client-ip", clientIp);
    }
    const cacheRule =
      request.method === "GET" ? EDGE_CACHE_RULES.find((rule) => rule.test(url.pathname)) : null;
    const edgeCache =
      cacheRule && typeof caches !== "undefined" && caches.default ? caches.default : null;
    const cacheKey = edgeCache ? new Request(url.toString(), { method: "GET" }) : null;
    if (edgeCache && cacheKey) {
      const hit = await edgeCache.match(cacheKey);
      if (hit) return hit;
    }
    const init = { method: request.method, headers, redirect: "follow" };
    if (request.method !== "GET" && request.method !== "HEAD") init.body = request.body;
    const upstream = await fetch(target.toString(), init);
    // Never expose synthetic harness metrics as the published verification
    // report. The mock remains available at /data/verification_report.json for
    // the demo page, but the canonical API says "insufficient_data".
    if (url.pathname === "/api/verification/report") {
      if (!upstream.ok) {
        return json({
          status: "insufficient_data",
          note: "No verification report published yet.",
        });
      }
      const data = await upstream.clone().json().catch(() => null);
      if (data?.mock === true) {
        return json({
          status: "insufficient_data",
          mock: true,
          note: "No published verification report yet; synthetic demo metrics are not exposed by the API.",
        });
      }
      return json(data);
    }
    // Fail closed at the edge while the VPS runs demo data: public alerts are
    // suppressed even if the older binary still evaluates them.
    if (url.pathname === "/api/alerts.json") {
      const data = await upstream.clone().json().catch(() => null);
      if (data && (data.data_mode === "demo_fallback" || data.shadow_mode === true)) {
        const demo = data.data_mode === "demo_fallback";
        data.alerts = [];
        data.alerts_count = 0;
        data.shadow_mode = true;
        data.public_feeds_withheld = true;
        data.withheld_reason =
          data.withheld_reason ||
          "shadow_mode: public alert feeds are withheld until the public-alert gate (G2/G3) is passed";
        data.suppressed_reason = demo ? "demo_data" : "shadow_mode";
        data.note = demo
          ? "Demo field: public alerts are suppressed until live GFS/GEFS data is available."
          : "Shadow mode: public alert feeds are withheld; use /api/alerts/preview and /api/verification for diagnostics.";
      }
      return json(data, upstream.status, { "cache-control": "no-store" });
    }
    // Verification counters may include demo-season alarms; label them so no
    // consumer mistakes them for skill on live data.
    if (url.pathname === "/api/verification" && (await demoField(env))) {
      const data = await upstream.clone().json().catch(() => null);
      if (data) {
        data.data_mode = "demo_fallback";
        data.demo = true;
        data.note = "Shadow counters include demo_fallback alerts; not a live skill result.";
      }
      return json(data, upstream.status);
    }
    // CAP carries status=Test, but a demo field must not publish 15 red areas.
    // Keep a valid CAP 1.2 envelope with a single "no alerts" info block.
    if (url.pathname === "/api/alerts.cap.xml" && (await demoField(env))) {
      const body = await upstream.clone().text();
      const envelope = body
        .replace(/<info>[\s\S]*?<\/info>/g, "")
        .replace(/<status>[\s\S]*?<\/status>/, "<status>Test</status>");
      const info = `  <info>
    <language>es-PY</language>
    <category>Met</category>
    <event>Sin alertas públicas</event>
    <urgency>Unknown</urgency>
    <severity>Unknown</severity>
    <certainty>Unknown</certainty>
    <senderName>Ara Alert (Experimental - NO OFICIAL DMH)</senderName>
    <headline>Sin alertas públicas: datos de demostración</headline>
    <description>El campo actual es de demostración; no se publican alertas públicas.</description>
    <instruction>Seguí los avisos oficiales de DMH-DINAC.</instruction>
    <web>https://www.ara-alert.com</web>
  </info>
`;
      return text(
        envelope.replace(/<\/alert>\s*$/, info + "</alert>"),
        "application/cap+xml; charset=utf-8",
        upstream.status
      );
    }
    // RSS has no status field: drop demo items so no reader presents them as
    // live warnings.
    if (url.pathname === "/api/alerts.rss" && (await demoField(env))) {
      const body = await upstream.clone().text();
      return text(
        body.replace(/<item>[\s\S]*?<\/item>/g, ""),
        "application/rss+xml; charset=utf-8",
        upstream.status
      );
    }
    // A shadow-only preview never dispatches, regardless of what the older
    // server binary reports.
    if (url.pathname === "/api/alerts/preview") {
      const data = await upstream.clone().json().catch(() => null);
      if (data && data.shadow_only === true) {
        data.would_dispatch = false;
        data.suppressed_reason = data.suppressed_reason || "shadow_mode";
      }
      return json(data, upstream.status, { "cache-control": "no-store" });
    }
    const responseHeaders = new Headers(upstream.headers);
    for (const [key, value] of Object.entries(CORS_HEADERS)) responseHeaders.set(key, value);
    if (!responseHeaders.has("link")) responseHeaders.set("link", DISCOVERY_LINK);
    if (cacheRule) {
      responseHeaders.set(
        "cache-control",
        `public, max-age=${cacheRule.ttl}, stale-while-revalidate=${cacheRule.swr}`
      );
      responseHeaders.delete("set-cookie");
    }
    // The IR frame changes every 10 minutes; a 4 h edge/browser cache would
    // keep a stale (or blank) frame after a producer fix.
    if (url.pathname === "/api/goes/c13.png" && !cacheRule) {
      responseHeaders.set("cache-control", "public, max-age=300");
    }
    const response = new Response(upstream.body, {
      status: upstream.status,
      statusText: upstream.statusText,
      headers: responseHeaders,
    });
    if (edgeCache && cacheKey && cacheRule && upstream.ok) {
      const put = edgeCache.put(cacheKey, response.clone()).catch(() => {});
      if (typeof context.waitUntil === "function") context.waitUntil(put);
      else await put;
    }
    return response;
  }

  return demo(request, url, env);
}
