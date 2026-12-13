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

  if (path === "/api/health") {
    return json({
      status: "ok",
      mode: "demo_fallback",
      shadow_mode: true,
      kill_switch: false,
      archive_entries: 0,
      archive_bytes: 0,
      archive_last_utc: null,
      radar: "out_of_service",
      generated_utc: now.toISOString(),
      checks: { app: "ok", api: "demo", feeds: "ok", archive: "demo" },
    });
  }

  if (path === "/api/sources") {
    return json([
      { id: "goes19", status: "archive" },
      { id: "dmh_emas", status: "archive" },
      { id: "metar", status: "archive" },
      { id: "ombg_una", status: "archive" },
      { id: "nwp", status: "archive" },
    ]);
  }

  if (path === "/api/stations/live") return json({ stations: [] });
  if (path === "/api/goes/glm.json") return json({ flashes: [] });
  if (path === "/api/goes/c13.png") return new Response("Not available in demo mode", { status: 404 });

  if (path === "/api/verification") {
    return json({
      protocol: "VERIFICATION_PROTOCOL.md",
      shadow_mode: true,
      targets: { pod_min: 0.6, far_max: 0.4 },
      live_stations_count: 0,
      live_storm_reports: 0,
      wake_low_triggered: false,
      archive_entries_recent: 13,
      citizen_reports_count: 0,
      shadow_metrics: { note: "demo_fallback" },
    });
  }

  if (path === "/api/verification/report") {
    try {
      const asset = await env.ASSETS.fetch(new URL("/data/verification_report.json", url));
      if (asset.ok) return asset;
    } catch { /* no asset binding */ }
    return json({ status: "pending", note: "No verification report published yet." }, 404);
  }

  if (path === "/api/alerts.json") return json(alertsJson(now));
  if (path === "/api/alerts.rss") return text(rssXml(now, site), "application/rss+xml; charset=utf-8");
  if (path === "/api/alerts.cap.xml") return text(capXml(now), "application/cap+xml; charset=utf-8");
  if (path === "/api/alerts/preview") return json({ alerts: [], shadow_mode: true, data_mode: "demo_fallback" });
  if (path === "/api/alerts/subscribe" && request.method === "POST") {
    return json({ ok: false, note: "Demo mode: subscriptions require the API server." }, 503);
  }

  if (path === "/api/reports") {
    if (request.method === "GET") return json([]);
    return json({ ok: false, note: "Demo mode: reports require the API server." }, 503);
  }

  if (path === "/api/reverse") return json({ label: null, source: "demo" });
  if (path === "/api/search") return json([]);
  if (path === "/api/push/vapid-key") return json({ configured: false });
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
      if (data && data.data_mode === "demo_fallback") {
        data.alerts = [];
        data.alerts_count = 0;
        data.shadow_mode = true;
        data.suppressed_reason = "demo_data";
        data.note = "Demo field: public alerts are suppressed until live GFS/GEFS data is available.";
      }
      return json(data, upstream.status);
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
      return json(data, upstream.status);
    }
    const responseHeaders = new Headers(upstream.headers);
    for (const [key, value] of Object.entries(CORS_HEADERS)) responseHeaders.set(key, value);
    if (!responseHeaders.has("link")) responseHeaders.set("link", DISCOVERY_LINK);
    return new Response(upstream.body, {
      status: upstream.status,
      statusText: upstream.statusText,
      headers: responseHeaders,
    });
  }

  return demo(request, url, env);
}
