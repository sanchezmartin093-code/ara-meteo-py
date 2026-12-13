/**
 * Cloudflare Pages Function for /a2a/*
 *
 * Implements the A2A v0.3.0 HTTP+JSON (REST) transport binding for Ára Alert.
 * - GET  /a2a/v1/tasks/:id        -> 404 TaskNotFoundError (stateless agent)
 * - POST /a2a/v1/tasks/:id:cancel -> 404 TaskNotFoundError
 * - POST /a2a/v1/message:send     -> Synchronous A2A Task backed by /api/*
 * - GET  /a2a/v1/card             -> Redirects/serves /.well-known/agent-card.json
 */

const CORS_HEADERS = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "GET, POST, OPTIONS",
  "access-control-allow-headers": "content-type, authorization",
  "access-control-max-age": "86400",
};

const JSON_HEADERS = {
  "content-type": "application/json; charset=utf-8",
  "cache-control": "no-store",
  ...CORS_HEADERS,
};

const DISCLAIMER =
  "Experimental shadow-mode nowcasting. NOT an official DMH-DINAC warning. " +
  "Official authority: Dirección de Meteorología e Hidrología (DMH-DINAC), Paraguay.";

const json = (data, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: JSON_HEADERS });

function a2aError(status, rpcStatus, reason, message, metadata = {}) {
  return json(
    {
      error: {
        code: status,
        status: rpcStatus,
        message,
        details: [
          {
            "@type": "type.googleapis.com/google.rpc.ErrorInfo",
            reason,
            domain: "a2a-protocol.org",
            metadata,
          },
        ],
      },
    },
    status
  );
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

function extractText(message) {
  if (!message || !Array.isArray(message.parts)) return "";
  return message.parts
    .map((part) => (typeof part?.text === "string" ? part.text : ""))
    .filter(Boolean)
    .join("\n")
    .trim();
}

async function resolveSkillQuery(context, queryText) {
  const q = queryText.toLowerCase();
  if (q.includes("verif") || q.includes("pod") || q.includes("far") || q.includes("csi") || q.includes("health") || q.includes("status")) {
    const [health, verification] = await Promise.all([
      apiGet(context, "/api/health"),
      apiGet(context, "/api/verification"),
    ]);
    return {
      skill: "verification",
      summary: `Ára Alert service health and shadow-mode verification metrics. ${DISCLAIMER}`,
      data: { health: health.data, verification: verification.data, disclaimer: DISCLAIMER },
    };
  }
  if (q.includes("source") || q.includes("goes") || q.includes("gfs") || q.includes("metar") || q.includes("fuente")) {
    const r = await apiGet(context, "/api/sources");
    return {
      skill: "verification",
      summary: `Ára Alert upstream meteorological data sources. ${DISCLAIMER}`,
      data: { sources: r.data, disclaimer: DISCLAIMER },
    };
  }
  if (q.includes("nowcast") || q.includes("hourly") || q.includes("grid") || q.includes("wind") || q.includes("rain") || q.includes("hail")) {
    const r = await apiGet(context, "/api/mvp_hourly.json");
    return {
      skill: "hourly-nowcast",
      summary: r.ok
        ? `Hourly nowcast hazard grid for Paraguay. ${DISCLAIMER}`
        : `Hourly nowcast grid is not published in this static deployment. ${DISCLAIMER}`,
      data: r.ok
        ? r.data
        : { available: false, mode: "demo_fallback", disclaimer: DISCLAIMER },
    };
  }
  if (q.includes("search") || q.includes("place") || q.includes("buscar") || q.includes("ciudad") || q.includes("barrio") || q.includes("where is") || q.includes("geocode")) {
    const cleaned = queryText
      .replace(/^(search|find|locate|buscar|place|geocode)\s*(for|place|city)?\s*/i, "")
      .trim() || "Asunción";
    const r = await apiGet(context, `/api/search?q=${encodeURIComponent(cleaned)}`);
    const rows = Array.isArray(r.data) ? r.data.slice(0, 5) : r.data ?? [];
    return {
      skill: "place-search",
      summary: `Place search results for "${cleaned}" in Paraguay. ${DISCLAIMER}`,
      data: { query: cleaned, results: rows, disclaimer: DISCLAIMER },
    };
  }
  const r = await apiGet(context, "/api/alerts.json");
  return {
    skill: "current-alerts",
    summary: `Current Ára Alert shadow-mode alert state for Paraguay. ${DISCLAIMER}`,
    data: r.data,
  };
}

export async function onRequest(context) {
  const { request, params } = context;

  if (request.method === "OPTIONS") {
    return new Response(null, { status: 204, headers: CORS_HEADERS });
  }

  const segments = Array.isArray(params.path)
    ? params.path
    : params.path
      ? [params.path]
      : [];
  const subPath = `/${segments.join("/")}`;

  // Service info / card discovery under /a2a
  if (request.method === "GET" && (subPath === "/" || subPath === "/v1/card")) {
    const url = new URL(request.url);
    const cardResp = await fetch(new URL("/.well-known/agent-card.json", url.origin).toString());
    if (cardResp.ok) {
      return new Response(cardResp.body, { status: 200, headers: JSON_HEADERS });
    }
    return a2aError(404, "NOT_FOUND", "CARD_NOT_FOUND", "Agent card not found");
  }

  // GET /a2a/v1/tasks -> ListTasks (stateless agent returns empty list)
  if (request.method === "GET" && subPath === "/v1/tasks") {
    return json({
      tasks: [],
      nextPageToken: "",
      pageSize: 0,
      totalSize: 0,
    });
  }

  // GET /a2a/v1/tasks/:id  or POST /a2a/v1/tasks/:id:cancel
  if (segments.length === 3 && segments[0] === "v1" && segments[1] === "tasks") {
    const rawId = segments[2];
    const taskId = rawId.endsWith(":cancel") ? rawId.slice(0, -":cancel".length) : rawId;
    if (request.method === "GET" || (request.method === "POST" && rawId.endsWith(":cancel"))) {
      return a2aError(
        404,
        "NOT_FOUND",
        "TASK_NOT_FOUND",
        `Task not found: ${taskId}`,
        { taskId }
      );
    }
    return a2aError(405, "INVALID_ARGUMENT", "METHOD_NOT_ALLOWED", "Method not allowed for task resource");
  }

  // POST /a2a/v1/message:send
  if (request.method === "POST" && subPath === "/v1/message:send") {
    let body;
    try {
      body = await request.json();
    } catch {
      return a2aError(400, "INVALID_ARGUMENT", "INVALID_JSON", "Request body must be valid JSON");
    }

    const userMessage = body?.message;
    if (!userMessage || typeof userMessage !== "object" || !Array.isArray(userMessage.parts)) {
      return a2aError(
        400,
        "INVALID_ARGUMENT",
        "INVALID_MESSAGE",
        "SendMessageRequest must include message.parts"
      );
    }

    const queryText = extractText(userMessage);
    let resolved;
    try {
      resolved = await resolveSkillQuery(context, queryText);
    } catch (error) {
      return a2aError(
        502,
        "UNAVAILABLE",
        "UPSTREAM_UNAVAILABLE",
        `Ára Alert upstream unavailable: ${String(error?.message || error)}`
      );
    }

    const taskId = crypto.randomUUID();
    const contextId = userMessage.contextId || crypto.randomUUID();
    const nowIso = new Date().toISOString();

    const agentMessage = {
      messageId: crypto.randomUUID(),
      contextId,
      taskId,
      role: "ROLE_AGENT",
      parts: [
        { text: resolved.summary },
        { data: resolved.data },
      ],
    };

    return json({
      id: taskId,
      contextId,
      status: {
        state: "TASK_STATE_COMPLETED",
        message: agentMessage,
        timestamp: nowIso,
      },
      artifacts: [
        {
          artifactId: crypto.randomUUID(),
          name: resolved.skill,
          parts: [
            { text: resolved.summary },
            { data: resolved.data },
          ],
        },
      ],
      history: [userMessage, agentMessage],
    });
  }

  return a2aError(
    404,
    "NOT_FOUND",
    "ENDPOINT_NOT_FOUND",
    `Unknown A2A endpoint: ${request.method} /a2a${subPath}`
  );
}
