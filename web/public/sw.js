const CACHE_NAME = "ara-alert-v13";
const CORE_ASSETS = [
  "/manifest.webmanifest",
  "/api/alerts.json",
  "/sobre/",
  "/metodologia/",
  "/faq/",
  "/datos/",
  "/privacidad/",
  "/site.css",
  "/favicon.ico",
  "/icon-192.png",
];

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches.open(CACHE_NAME).then((cache) =>
      // Cache each asset independently: a missing /api feed must not break offline docs.
      Promise.allSettled(CORE_ASSETS.map((url) => cache.add(url)))
    )
  );
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches.keys().then((keys) =>
      Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k)))
    )
  );
  self.clients.claim();
});

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (event.request.method !== "GET" || url.origin !== self.location.origin) return;

  // Never write the multi-megabyte hourly grid (or the demo snapshot) into
  // Cache Storage. Frame binaries are fetched on demand and cached in memory;
  // storing them in Cache Storage would consume tens of MB on low-end phones.
  if (
    url.pathname === "/api/mvp_hourly.json" ||
    url.pathname === "/data/mvp_hourly.json" ||
    url.pathname.startsWith("/api/mvp_hourly/frame/")
  ) {
    event.respondWith(fetch(event.request));
    return;
  }

  // Network-first for HTML navigation, live API, and small JSON metadata (falls back to cache offline)
  if (
    event.request.mode === "navigate" ||
    url.pathname === "/" ||
    url.pathname === "/index.html" ||
    url.pathname.startsWith("/api/") ||
    url.pathname.endsWith(".json")
  ) {
    event.respondWith(
      fetch(event.request)
        .then((res) => {
          if (res.ok) {
            const clone = res.clone();
            caches.open(CACHE_NAME).then((c) => c.put(event.request, clone));
          }
          return res;
        })
        .catch(() => caches.match(event.request))
    );
    return;
  }

  // Cache-first for content-hashed static assets (/assets/*)
  event.respondWith(
    caches.match(event.request).then((cached) => cached || fetch(event.request))
  );
});

// Optional notification action buttons (max 2, per the Notification API).
function normalizeActions(raw) {
  if (!Array.isArray(raw)) return [];
  return raw
    .filter((a) => a && a.action)
    .slice(0, 2)
    .map((a) => ({
      action: String(a.action),
      title: String(a.title || a.label || a.action),
      ...(a.url ? { url: String(a.url) } : {}),
    }));
}

// Web Push handler (RFC 8030 / VAPID) with deduplication tag
self.addEventListener("push", (event) => {
  let data = {
    title: "Ára Alert · Aviso Meteorológico",
    body: "Revisá el estado del tiempo para tu zona (Experimental · NO OFICIAL DMH).",
    tag: "ara-alert-general",
    url: "/",
    level: "amarillo",
    renotify: false,
    actions: [],
  };
  if (event.data) {
    try {
      const parsed = event.data.json();
      data = { ...data, ...parsed };
    } catch {
      data.body = event.data.text() || data.body;
    }
  }

  const level = String(data.level || "").toLowerCase();
  const isRed = level === "rojo";
  const actions = normalizeActions(data.actions);
  const rawTimestamp = Number(data.timestamp);
  const timestamp = Number.isFinite(rawTimestamp) && rawTimestamp > 0 ? rawTimestamp : Date.now();

  const options = {
    body: data.body,
    icon: "/icon-192.png",
    badge: "/icon-192.png",
    tag: data.tag || "ara-alert-general",
    renotify: isRed || Boolean(data.renotify),
    silent: false,
    requireInteraction: isRed,
    timestamp,
    data: {
      url: data.url || "/",
      level,
      actions,
    },
  };
  if (actions.length) options.actions = actions;

  event.waitUntil(self.registration.showNotification(data.title, options));
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const meta = event.notification.data || {};
  const actions = Array.isArray(meta.actions) ? meta.actions : [];
  const chosen = event.action ? actions.find((a) => a && a.action === event.action) : null;
  const targetUrl = (chosen && chosen.url) || meta.url || "/";

  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((clients) => {
      for (const client of clients) {
        if ("focus" in client) {
          client.navigate(targetUrl).catch(() => {});
          return client.focus();
        }
      }
      return self.clients.openWindow(targetUrl);
    })
  );
});

// The browser rotated or expired the push subscription (Chrome/Firefox).
// Re-subscribe with the same VAPID key and let the server swap the endpoint.
// Best-effort: failures are ignored until the server endpoint ships.
self.addEventListener("pushsubscriptionchange", (event) => {
  event.waitUntil(
    (async () => {
      try {
        const oldSubscription = event.oldSubscription;
        const oldOptions = oldSubscription && oldSubscription.options;
        if (!oldOptions || !oldOptions.applicationServerKey) return;

        const subscription = await self.registration.pushManager.subscribe({
          userVisibleOnly: true,
          applicationServerKey: oldOptions.applicationServerKey,
        });
        if (!subscription) return;

        await fetch("/api/alerts/resubscribe", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            old_endpoint: oldSubscription.endpoint,
            subscription: subscription.toJSON(),
          }),
        });
      } catch {
        /* ignore silently: the user can re-enable notifications from the app */
      }
    })()
  );
});
