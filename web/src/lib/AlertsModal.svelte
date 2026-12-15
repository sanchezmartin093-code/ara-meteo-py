<script>
  import { onMount } from "svelte";
  import { PY_DEPARTMENTS } from "./departments.js";
  import { activePlace, savePlace } from "./savedPlaces.js";
  import { formatAsuncionHour, sampleGridValue } from "./geo.js";
  import { STATIC_MODE } from "./mode.js";
  import DataStateNote from "./DataStateNote.svelte";

  let {
    open = false,
    mvpData = null,
    onClose = () => {},
  } = $props();

  function loadPref(key, fallback) {
    if (typeof localStorage === "undefined") return fallback;
    const raw = localStorage.getItem(key);
    return raw !== null ? Number(raw) : fallback;
  }

  let deptId = $state(
    activePlace()?.deptId ||
    (typeof localStorage !== "undefined" && localStorage.getItem("ara_alert_dept")) ||
    "CEN"
  );
  let minWind = $state(loadPref("ara_alert_wind", 70));
  let minRain = $state(loadPref("ara_alert_rain", 75));
  let minRaudal = $state(loadPref("ara_alert_raudal", 60));
  let quietStart = $state(loadPref("ara_alert_qstart", 23));
  let quietEnd = $state(loadPref("ara_alert_qend", 6));
  let saveMsg = $state("");
  let pushStatus = $state("");
  let emailInput = $state("");
  let emailStatus = $state("");
  let emailHoneypot = $state("");
  let pushEndpoint = $state(null);
  let pushDenied = $state(false);
  let iosNeedsInstall = $state(false);
  let autoOpen = $state(false);

  const isOpen = $derived(open || autoOpen);
  const telegramChannelUrl = "https://t.me/ara_alert_py";
  const telegramBotUrl = $derived(`https://t.me/alert_ara_bot?start=dept_${deptId}`);

  function detectIosNeedsInstall() {
    if (typeof window === "undefined" || typeof navigator === "undefined") return false;
    const ua = navigator.userAgent || "";
    const isIos =
      /iPad|iPhone|iPod/.test(ua) ||
      (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
    const isSafari = /Safari\//.test(ua) && !/CriOS|FxiOS|EdgiOS|OPiOS/.test(ua);
    const standalone =
      navigator.standalone === true ||
      (typeof window.matchMedia === "function" &&
        window.matchMedia("(display-mode: standalone)").matches);
    return isIos && isSafari && !standalone;
  }

  async function refreshPushState() {
    if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) return;
    try {
      const reg = await navigator.serviceWorker.getRegistration();
      const sub = reg ? await reg.pushManager.getSubscription() : null;
      pushEndpoint = sub ? sub.endpoint : null;
    } catch {
      pushEndpoint = null;
    }
  }

  function closeAlerts() {
    autoOpen = false;
    onClose();
  }

  onMount(() => {
    iosNeedsInstall = detectIosNeedsInstall();
    pushDenied =
      typeof Notification !== "undefined" && Notification.permission === "denied";
    try {
      // PWA shortcut / direct link: /?avisos=1 opens this panel.
      if (new URLSearchParams(window.location.search).get("avisos") === "1") {
        autoOpen = true;
      }
    } catch {
      /* ignore malformed URL */
    }
    void refreshPushState();
  });

  function urlBase64ToUint8Array(base64String) {
    const padding = "=".repeat((4 - (base64String.length % 4)) % 4);
    const base64 = (base64String + padding).replace(/-/g, "+").replace(/_/g, "/");
    const rawData = atob(base64);
    return Uint8Array.from([...rawData].map((c) => c.charCodeAt(0)));
  }

  async function enableDevicePush() {
    if (STATIC_MODE) {
      pushStatus = "Modo demo: Web Push requiere el servidor API.";
      return;
    }
    if (mvpData?.meta?.data_mode === "demo_fallback") {
      pushStatus = "Datos demo: notificaciones deshabilitadas hasta que haya GFS live.";
      return;
    }
    if (typeof window === "undefined" || !("Notification" in window) || !("serviceWorker" in navigator)) {
      pushStatus = "Este navegador no soporta Web Push.";
      return;
    }
    const perm = await Notification.requestPermission();
    if (perm !== "granted") {
      pushDenied = true;
      pushStatus = "Permiso de notificaciones denegado. Podés recibir avisos por Telegram.";
      return;
    }
    pushDenied = false;
    pushStatus = "Registrando dispositivo...";
    try {
      const vapidRes = await fetch("/api/push/vapid-key");
      const vapid = vapidRes.ok ? await vapidRes.json() : { configured: false };
      let pushSubscription = null;
      if (vapid.configured && vapid.public_key) {
        const reg = await navigator.serviceWorker.ready;
        const sub = await reg.pushManager.subscribe({
          userVisibleOnly: true,
          applicationServerKey: urlBase64ToUint8Array(vapid.public_key),
        });
        const j = sub.toJSON();
        pushSubscription = { endpoint: j.endpoint, keys: j.keys };
      }
      const res = await fetch("/api/alerts/subscribe", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          dept_id: deptId,
          channel: pushSubscription ? "web_push" : "web_push_shadow",
          min_wind_pct: minWind,
          min_rain_pct: minRain,
          min_raudal_pct: minRaudal,
          quiet_start_h: quietStart,
          quiet_end_h: quietEnd,
          push_subscription: pushSubscription,
        }),
      });
      if (res.ok) {
        const data = await res.json();
        pushStatus = data.push_registered
          ? "Dispositivo suscrito a Web Push (VAPID)."
          : "Permiso concedido · Preferencias guardadas (servidor en modo shadow sin VAPID_PUBLIC_KEY).";
        await refreshPushState();
        return;
      }
    } catch { /* fallback */ }
    pushStatus = "Notificaciones locales habilitadas (modo offline/shadow).";
    await refreshPushState();
  }

  async function disableDevicePush() {
    if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) {
      pushStatus = "Este navegador no soporta Web Push.";
      return;
    }
    pushStatus = "Desactivando...";
    let endpoint = pushEndpoint;
    try {
      const reg = await navigator.serviceWorker.getRegistration();
      const sub = reg ? await reg.pushManager.getSubscription() : null;
      if (!sub) {
        pushEndpoint = null;
        pushStatus = "No hay notificaciones activas en este dispositivo.";
        return;
      }
      endpoint = sub.endpoint;
      const removed = await sub.unsubscribe();
      if (!removed) {
        pushStatus = "No se pudo desactivar las notificaciones en este navegador.";
        return;
      }
      pushEndpoint = null;
      pushStatus = "Notificaciones desactivadas en este dispositivo.";
    } catch {
      pushStatus = "No se pudo desactivar las notificaciones en este navegador.";
      return;
    }
    // Server-side cleanup is best-effort: a 404 (endpoint not implemented yet)
    // must not block the local unsubscribe.
    try {
      await fetch("/api/alerts/unsubscribe", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ endpoint }),
      });
    } catch { /* local unsubscribe already succeeded */ }
  }

  const dept = $derived(PY_DEPARTMENTS.find((d) => d.id === deptId) || PY_DEPARTMENTS[1]);

  // Compute live CAP 3-line preview for selected department (mirrors Rust `evaluate_alert_rules`)
  const preview = $derived.by(() => {
    if (!mvpData) return null;
    const grid = mvpData.meta.grid;
    const hours = mvpData.meta.forecast_hours;

    let bestVal = 0;
    let bestPhenom = "Sin amenaza significativa";
    let bestHour = 0;
    let action = "Monitoreo normal.";

    for (const h of hours) {
      const f = mvpData.frames?.[String(h)];
      if (!f) continue;
      const w = Math.round(sampleGridValue(f.wind_gust, grid, dept.lon, dept.lat) * 100);
      const r = Math.round(sampleGridValue(f.rain, grid, dept.lon, dept.lat) * 100);
      const fl = Math.round(sampleGridValue(f.flash_flood, grid, dept.lon, dept.lat) * 100);

      if (w >= minWind && w > bestVal) {
        bestVal = w;
        bestPhenom = "Viento / Wake Low";
        bestHour = h;
        action = "Señal informativa compatible con ráfagas fuertes; consultá avisos oficiales.";
      }
      if (fl >= minRaudal && fl > bestVal) {
        bestVal = fl;
        bestPhenom = "Riesgo de Raudal";
        bestHour = h;
        action = "Señal informativa compatible con anegamiento urbano; consultá avisos oficiales.";
      }
      if (r >= minRain && r > bestVal) {
        bestVal = r;
        bestPhenom = "Lluvia intensa (≥15 mm/h) / Tormenta";
        bestHour = h;
        action = "Señal informativa compatible con tormenta intensa; consultá avisos oficiales.";
      }
    }

    if (bestVal === 0) {
      return {
        level: "ninguno",
        headline: `Sin alertas sobre tus umbrales en ${dept.name}`,
        eta: "Próximas 24h",
        action,
        wouldDispatch: false,
        reason: "Ningún fenómeno supera tus umbrales configurados.",
      };
    }

    const level = bestVal >= 85 ? "rojo" : bestVal >= 70 ? "naranja" : "amarillo";
    const badge =
      level === "rojo"
        ? "🔴 ALERTA ROJA"
        : level === "naranja"
        ? "🟠 ALERTA NARANJA"
        : "🟡 ALERTA AMARILLA";

    const etaTime = formatAsuncionHour(mvpData.meta.generated_utc, bestHour);
    return {
      level,
      headline: `${badge} · ${bestPhenom} en ${dept.name}`,
      eta: `Ventana estimada: +${bestHour}h (${etaTime} PY) · máx ${bestVal}%`,
      action: `${action} NO OFICIAL DMH.`,
      wouldDispatch: true,
      reason: null,
    };
  });

  // Server alert for the selected department. This is the source of truth for
  // the two-layer view: hazard severity, civil-protection level and the
  // impact matrix. The local `preview` below only simulates user thresholds.
  let serverAlert = $state(null);
  let serverAlertState = $state("idle"); // idle | loading | ready | error

  const SEVERITY_ES = {
    none: "sin peligro",
    minor: "menor",
    moderate: "moderado",
    severe: "severo",
    extreme: "extremo",
  };
  const ACTION_ES = {
    informativo: "informativo",
    amarillo: "amarillo",
    naranja: "naranja",
    rojo: "rojo",
    ninguno: "sin alerta",
  };
  const IMPACT_ES = {
    low: "bajo",
    moderate: "moderado",
    high: "alto",
    extreme: "extremo",
  };
  const severityLabel = (v) => SEVERITY_ES[v] ?? v ?? "—";
  const actionLabel = (v) => ACTION_ES[v] ?? v ?? "—";
  const impactLabel = (v) => IMPACT_ES[v] ?? v ?? "—";

  // Sectoral impacts (static OSM exposure × hazard). Rendered only when the
  // alert engine publishes `sectoral_impacts`; never inferred client-side.
  const SECTORAL_CARDS = [
    { key: "urban_flash_flood_raudales", icon: "🌊", label: "Raudal" },
    { key: "power_grid", icon: "⚡", label: "Red eléctrica" },
    { key: "road_mobility", icon: "🚗", label: "Movilidad" },
    { key: "outdoor_safety", icon: "🌳", label: "Aire libre" },
  ];
  const LEVEL_COLOR = {
    informativo: "#22c55e",
    amarillo: "#eab308",
    naranja: "#f97316",
    rojo: "#ef4444",
  };
  const levelColor = (v) => LEVEL_COLOR[v] ?? "#94a3b8";

  const sectoralCards = $derived.by(() => {
    const si = serverAlert?.sectoral_impacts;
    if (!si) return [];
    return SECTORAL_CARDS.map((card) => {
      const sector = si[card.key];
      if (!sector) return null;
      const risk = typeof sector.risk_index === "number" ? sector.risk_index : null;
      const hazard = typeof sector.index === "number" ? sector.index : null;
      const value = risk ?? hazard;
      return {
        ...card,
        level: sector.level,
        levelText: actionLabel(sector.level),
        color: levelColor(sector.level),
        value,
        valueKind: risk !== null ? "riesgo" : "peligro",
        vulnerabilityStatus: sector.vulnerability_status ?? null,
        driver: sector.driver ?? "",
      };
    }).filter(Boolean);
  });
  const sectoralOverall = $derived(serverAlert?.sectoral_impacts?.overall ?? null);
  const sectoralVulnMissing = $derived(
    sectoralCards.filter((c) => c.vulnerabilityStatus === "not_available").length
  );

  $effect(() => {
    const id = String(deptId).toUpperCase();
    if (STATIC_MODE || typeof fetch !== "function") {
      serverAlert = null;
      serverAlertState = "idle";
      return;
    }
    let cancelled = false;
    serverAlert = null;
    serverAlertState = "loading";
    fetch(`/api/alerts.json?dept=${encodeURIComponent(id)}`, {
      headers: { accept: "application/json" },
    })
      .then((res) => (res.ok ? res.json() : null))
      .then((data) => {
        if (cancelled) return;
        const alerts = Array.isArray(data?.alerts) ? data.alerts : [];
        serverAlert =
          alerts.find(
            (a) => String(a?.area?.dept_id ?? "").toUpperCase() === id
          ) ??
          alerts[0] ??
          null;
        serverAlertState = "ready";
      })
      .catch(() => {
        if (cancelled) return;
        serverAlert = null;
        serverAlertState = "error";
      });
    return () => {
      cancelled = true;
    };
  });

  async function savePreferences() {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("ara_alert_dept", deptId);
      localStorage.setItem("ara_alert_wind", String(minWind));
      localStorage.setItem("ara_alert_rain", String(minRain));
      localStorage.setItem("ara_alert_raudal", String(minRaudal));
      localStorage.setItem("ara_alert_qstart", String(quietStart));
      localStorage.setItem("ara_alert_qend", String(quietEnd));
    }
    const savedDept = PY_DEPARTMENTS.find((d) => d.id === deptId);
    if (savedDept) savePlace({ id: `dept-${savedDept.id}`, label: savedDept.name, deptId: savedDept.id });
    saveMsg = "Guardando...";
    if (STATIC_MODE) {
      saveMsg = "Preferencias guardadas localmente (modo demo).";
      return;
    }
    if (mvpData?.meta?.data_mode === "demo_fallback") {
      saveMsg = "Preferencias guardadas localmente. Sin envíos hasta que haya GFS live.";
      return;
    }
    try {
      const res = await fetch("/api/alerts/subscribe", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          dept_id: deptId,
          channel: "web_push_shadow",
          min_wind_pct: minWind,
          min_rain_pct: minRain,
          min_raudal_pct: minRaudal,
          quiet_start_h: quietStart,
          quiet_end_h: quietEnd,
        }),
      });
      if (res.ok) {
        const data = await res.json();
        saveMsg = data.note;
        return;
      }
    } catch { /* offline / static fallback */ }
    saveMsg = "Preferencias guardadas localmente (sin GPS en servidor · shadow_mode = true).";
  }

  async function subscribeEmail() {
    if (STATIC_MODE) {
      emailStatus = "Modo demo: el correo requiere el servidor API.";
      return;
    }
    const email = emailInput.trim();
    if (!email || !email.includes("@")) {
      emailStatus = "Ingresá un correo válido.";
      return;
    }
    emailStatus = "Enviando confirmación...";
    try {
      const res = await fetch("/api/alerts/email/subscribe", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          email,
          dept_id: deptId,
          min_level: "amarillo",
          hazards: ["severe_wind", "torrential_rain", "hail", "flash_flood"],
          quiet_start_h: quietStart,
          quiet_end_h: quietEnd,
          website: emailHoneypot,
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (res.ok) {
        emailStatus = data.message || "Revisá tu correo para confirmar la suscripción.";
        emailInput = "";
      } else {
        emailStatus = data.note || data.message || "No se pudo iniciar la suscripción por correo.";
      }
    } catch {
      emailStatus = "No se pudo conectar al servidor.";
    }
  }

  let helpKey = $state(null);
  function toggleHelp(k) {
    helpKey = helpKey === k ? null : k;
  }

  function applyPreset(mode) {
    if (mode === "default") {
      minWind = 70;
      minRain = 75;
      minRaudal = 60;
      quietStart = 23;
      quietEnd = 6;
      saveMsg = "Perfil predeterminado aplicado (70% ráfaga ≥70 km/h · 75% lluvia ≥15 mm/h · 60% índice de raudal).";
    } else if (mode === "sensitive") {
      minWind = 55;
      minRain = 60;
      minRaudal = 45;
      saveMsg = "Perfil sensible aplicado (más anticipación, posibles más avisos).";
    } else {
      minWind = 85;
      minRain = 85;
      minRaudal = 80;
      saveMsg = "Perfil solo extremo aplicado (únicamente eventos severos).";
    }
  }
</script>

{#if isOpen}
  <div class="bulletin-backdrop" role="dialog" aria-modal="true" aria-label="Configurar alertas anti-fatiga">
    <div class="bulletin-modal">
      <header class="bm-head">
        <div>
          <h2>🔔 Alertas Anti-Fatiga (Shadow Mode)</h2>
          <p class="bm-sub">
            Privacidad Ley 7593/2025: solo se guarda tu departamento, nunca tu GPS exacto.
          </p>
        </div>
        <button class="sheet-close" onclick={closeAlerts} aria-label="Cerrar alertas">✕</button>
      </header>

      <div class="al-form">
        <div class="al-onboarding" role="group" aria-label="Pasos para activar avisos">
          <span><b>1</b> Elegí tu departamento</span>
          <span><b>2</b> Ajustá tus umbrales</span>
          <span><b>3</b> Guardá y activá un canal</span>
        </div>
        <div class="bm-tabs" style="margin-bottom: 0.4rem;">
          <button class="bm-tab" type="button" onclick={() => applyPreset("default")}>⭐ Predeterminado</button>
          <button class="bm-tab" type="button" onclick={() => applyPreset("sensitive")}>🛡 Sensible</button>
          <button class="bm-tab" type="button" onclick={() => applyPreset("extreme")}>🔴 Solo extremo</button>
        </div>

        <label class="al-row">
          <span>Departamento / Zona</span>
          <select bind:value={deptId}>
            {#each PY_DEPARTMENTS as d}
              <option value={d.id}>{d.name} ({d.region})</option>
            {/each}
          </select>
        </label>

        <label class="al-slider">
          <div>
            <span>
              💨 Avisar si ráfaga ≥70 km/h (prob.) ≥
              <button type="button" class="bm-tab" style="padding:1px 6px;font-size:11px;margin-left:4px;" onclick={(e) => { e.preventDefault(); toggleHelp("wind"); }}>?</button>
            </span>
            <strong>{minWind}%</strong>
          </div>
          <input type="range" min="30" max="95" step="5" bind:value={minWind} />
          {#if helpKey === "wind"}
            <small class="bm-sub" style="display:block;margin-top:4px;">Probabilidad de ráfagas fuertes (≥ 65–75 km/h). 70% es el equilibrio recomendado para evitar falsas alarmas.</small>
          {/if}
        </label>

        <label class="al-slider">
          <div>
            <span>
              🌧 Avisar si lluvia intensa (≥15 mm/h) ≥
              <button type="button" class="bm-tab" style="padding:1px 6px;font-size:11px;margin-left:4px;" onclick={(e) => { e.preventDefault(); toggleHelp("rain"); }}>?</button>
            </span>
            <strong>{minRain}%</strong>
          </div>
          <input type="range" min="30" max="95" step="5" bind:value={minRain} />
          {#if helpKey === "rain"}
            <small class="bm-sub" style="display:block;margin-top:4px;">Probabilidad GEFS de lluvia ≥15 mm/h en tu departamento (no es P(≥1 mm/h) ni lluvia acumulada).</small>
          {/if}
        </label>

        <label class="al-slider">
          <div>
            <span>
              🌊 Avisar si índice de raudal ≥
              <button type="button" class="bm-tab" style="padding:1px 6px;font-size:11px;margin-left:4px;" onclick={(e) => { e.preventDefault(); toggleHelp("raudal"); }}>?</button>
            </span>
            <strong>{minRaudal}%</strong>
          </div>
          <input type="range" min="30" max="95" step="5" bind:value={minRaudal} />
          {#if helpKey === "raudal"}
            <small class="bm-sub" style="display:block;margin-top:4px;">Índice de raudal no calibrado (lluvia intensa, humedad previa y susceptibilidad urbana); no es una probabilidad ni profundidad de agua.</small>
          {/if}
        </label>

        <div class="al-quiet">
          <span>🌙 Silencio nocturno (solo Naranja/Rojo despiertan):</span>
          <div class="al-quiet-inputs">
            <select bind:value={quietStart} aria-label="Inicio silencio">
              {#each [20, 21, 22, 23, 0] as h}<option value={h}>{String(h).padStart(2, "0")}:00</option>{/each}
            </select>
            <span>a</span>
            <select bind:value={quietEnd} aria-label="Fin silencio">
              {#each [5, 6, 7, 8] as h}<option value={h}>{String(h).padStart(2, "0")}:00</option>{/each}
            </select>
          </div>
        </div>
      </div>

      {#if mvpData?.meta?.data_mode === "demo_fallback"}
        <DataStateNote
          kind="demo"
          title="Datos de demostración"
          detail="No son un aviso real. Las alertas y la vista previa permanecen deshabilitadas hasta que haya GFS live."
        />
      {/if}

      {#if serverAlert && mvpData?.meta?.data_mode !== "demo_fallback"}
        <section class="al-impact" aria-label="Aviso del motor e impactos esperados">
          <div class="al-prev-tag">
            Motor Ára Alert · {dept.name}{serverAlert.shadow ? " · modo sombra" : ""} · experimental
          </div>
          <div class="al-impact-head">
            <span>
              Peligro meteorológico:
              <strong>{severityLabel(serverAlert.hazard_severity)}</strong>
            </span>
            <span>
              Protección civil:
              <strong>{actionLabel(serverAlert.civil_protection_level ?? serverAlert.level)}</strong>
            </span>
          </div>
          <div class="al-impact-level">
            Impacto esperado:
            <strong>{impactLabel(serverAlert.impact?.level)}</strong>
          </div>
          {#if serverAlert.impact?.expected?.length}
            <ul class="al-impact-list">
              {#each serverAlert.impact.expected as item}
                <li>{item}</li>
              {/each}
            </ul>
          {/if}
          {#if sectoralCards.length}
            <div
              role="group"
              aria-label="Impactos sectoriales estimados"
              style="display:flex;flex-direction:column;gap:5px;margin-top:2px;"
            >
              <div
                class="al-prev-tag"
                style="display:flex;align-items:baseline;justify-content:space-between;gap:8px;flex-wrap:wrap;text-transform:none;"
              >
                <span style="text-transform:uppercase;">Impactos sectoriales</span>
                {#if sectoralOverall}
                  <span
                    style={`font-size:10px;font-weight:700;color:${levelColor(sectoralOverall)};border:1px solid ${levelColor(sectoralOverall)}66;border-radius:999px;padding:1px 7px;text-transform:capitalize;`}
                    aria-label={`Nivel sectorial general: ${actionLabel(sectoralOverall)}`}
                  >
                    General: {actionLabel(sectoralOverall)}
                  </span>
                {/if}
              </div>
              <div
                class="verif-grid"
                style="grid-template-columns:repeat(2,minmax(0,1fr));"
                role="list"
              >
                {#each sectoralCards as card (card.key)}
                  <div
                    class="hm-cell"
                    role="listitem"
                    style={`border-color:${card.color}55;border-left:3px solid ${card.color};padding:5px 6px;`}
                    title={card.driver || undefined}
                    aria-label={`${card.label}: nivel ${card.levelText}, ${card.valueKind} ${card.value ?? "sin dato"} de 100${card.driver ? ` (${card.driver})` : ""}`}
                  >
                    <span class="hm-k" style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">
                      {card.icon} {card.label}
                    </span>
                    <span class="hm-v" style={`color:${card.color};`}>
                      {card.value ?? "—"}
                    </span>
                    <span
                      style={`display:block;font-size:10px;font-weight:700;color:${card.color};text-transform:capitalize;line-height:1.2;`}
                    >
                      {card.levelText}
                    </span>
                    <span style="display:block;font-size:9px;color:var(--muted);line-height:1.2;">
                      {card.valueKind} · 0–100
                    </span>
                  </div>
                {/each}
              </div>
              <small class="al-impact-note">
                Exposición estática OSM; no calibrada con impactos observados. No es un aviso.
                {#if sectoralVulnMissing > 0}
                  Vulnerabilidad no disponible en {sectoralVulnMissing}
                  {sectoralVulnMissing === 1 ? "sector" : "sectores"}: se muestra el índice de
                  peligro.
                {/if}
              </small>
            </div>
          {/if}
          {#if serverAlert.impact?.basis === "expert_defined_phase0_uncalibrated"}
            <small class="al-impact-note">
              Matriz experta de Fase 0; todavía no calibrada con impactos observados.
            </small>
          {/if}
        </section>
      {:else if serverAlertState === "ready" && preview && preview.level !== "ninguno" && mvpData?.meta?.data_mode !== "demo_fallback"}
        <section class="al-impact al-impact-local" aria-label="Vista previa local de impacto">
          <div class="al-prev-tag">Vista previa local · sin aviso del motor para {dept.name}</div>
          <div>
            Nivel de protección civil estimado:
            <strong>{actionLabel(preview.level)}</strong>.
          </div>
          <small class="al-impact-note">
            Los impactos esperados aparecen cuando el motor publica una alerta para tu departamento.
          </small>
        </section>
      {/if}

      {#if preview && mvpData?.meta?.data_mode !== "demo_fallback"}
        <section class="al-preview" class:al-none={preview.level === "ninguno"}>
          <div class="al-prev-tag">Vista previa CAP (3 líneas · Histéresis 20m · Máx 4/día)</div>
          <strong>{preview.headline}</strong>
          <div>{preview.eta}</div>
          <div class="al-prev-act">{preview.action}</div>
        </section>
      {/if}

      <div class="al-actions">
        <button class="bm-jump-btn" onclick={savePreferences}>
          Guardar preferencias (Shadow)
        </button>
        <button
          class="bm-tab"
          type="button"
          onclick={enableDevicePush}
          disabled={mvpData?.meta?.data_mode === "demo_fallback"}
          title={mvpData?.meta?.data_mode === "demo_fallback"
            ? "Datos demo: notificaciones deshabilitadas hasta que haya GFS live"
            : "Activar notificaciones en este dispositivo"}
        >
          🔔 Activar notificaciones en este dispositivo
        </button>
        {#if pushEndpoint}
          <button class="bm-tab" type="button" onclick={disableDevicePush}>
            🔕 Desactivar notificaciones en este dispositivo
          </button>
        {/if}
        {#if saveMsg}
          <span class="al-saved">{saveMsg}</span>
        {/if}
        {#if pushStatus}
          <span class="al-saved" aria-live="polite">{pushStatus}</span>
        {/if}
      </div>

      {#if iosNeedsInstall}
        <div
          role="note"
          style="background:rgba(56,189,248,0.10);border:1px solid rgba(56,189,248,0.45);border-radius:10px;padding:8px 10px;font-size:11.5px;color:#e0f2fe;"
        >
          📱 En iPhone/iPad, Web Push necesita iOS 16.4 o superior y la app instalada.
          Tocá <strong>Compartir → Agregar a inicio</strong>, abrí Ára Alert desde el ícono
          y volvé a activar las notificaciones. Mientras tanto, usá Telegram.
        </div>
      {/if}

      <section
        aria-label="Avisos por Telegram"
        style="background:rgba(15,23,42,0.75);border:1px solid var(--border);border-radius:10px;padding:10px;display:flex;flex-direction:column;gap:6px;"
      >
        <strong style="font-size:12px;">✈️ Otro canal: Telegram</strong>
        <p class="bm-sub" style="margin:0;">
          {#if mvpData?.meta?.data_mode === "demo_fallback"}
            Datos de demostración: los avisos por Telegram están deshabilitados hasta que haya GFS live.
          {:else if pushDenied}
            Bloqueaste las notificaciones del navegador. El bot avisa por chat sin pedir permisos.
          {:else if pushEndpoint}
            Web Push ya está activo en este dispositivo. Podés sumar Telegram como respaldo.
          {:else}
            Sin instalar nada ni dar permisos al navegador: el bot te escribe por chat.
          {/if}
        </p>
        {#if mvpData?.meta?.data_mode !== "demo_fallback"}
          <a
            class="bm-tab"
            style="justify-content:center;text-decoration:none;"
            href={telegramBotUrl}
            target="_blank"
            rel="noopener noreferrer"
            aria-label={`Recibí avisos por Telegram para ${dept.name} (abre Telegram)`}
          >
            ✈️ Recibí avisos por Telegram
          </a>
          <a
            class="bm-tab"
            style="justify-content:center;text-decoration:none;"
            href={telegramChannelUrl}
            target="_blank"
            rel="noopener noreferrer"
            aria-label="Canal público de Telegram (abre Telegram)"
          >
            📣 Canal público · @ara_alert_py
          </a>
        {/if}
        <small class="bm-sub">
          {#if mvpData?.meta?.data_mode === "demo_fallback"}
            Sin enlaces activos mientras el campo sea demo.
          {:else}
            El bot abre con tu departamento: {dept.name}. No pedimos tu número ni tu ubicación exacta.
          {/if}
        </small>
      </section>

      <section
        aria-label="Resumen por correo electrónico"
        style="background:rgba(15,23,42,0.75);border:1px solid var(--border);border-radius:10px;padding:10px;display:flex;flex-direction:column;gap:6px;"
      >
        <strong style="font-size:12px;">📧 Resumen por correo electrónico</strong>
        <p class="bm-sub" style="margin:0;">
          Resumen matutino y avisos según tus umbrales para {dept.name}. Doble confirmación obligatoria; podés darte de baja con un enlace en cada correo.
        </p>
        <div style="display:flex;gap:6px;flex-wrap:wrap;align-items:center;">
          <input
            class="rep-input"
            type="email"
            inputmode="email"
            autocomplete="email"
            maxlength="254"
            placeholder="nombre@ejemplo.com"
            aria-label="Correo electrónico para el resumen"
            bind:value={emailInput}
            onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); void subscribeEmail(); } }}
            style="flex:1;min-width:180px;"
          />
          <button class="bm-tab" type="button" onclick={subscribeEmail}>
            Suscribirme por correo
          </button>
        </div>
        <input
          type="text"
          tabindex="-1"
          autocomplete="off"
          aria-hidden="true"
          bind:value={emailHoneypot}
          style="position:absolute;left:-9999px;width:1px;height:1px;opacity:0;"
        />
        {#if emailStatus}
          <span class="al-saved" aria-live="polite">{emailStatus}</span>
        {/if}
        <small class="bm-sub">
          Guardamos tu correo solo en el registro privado del servidor (Ley 7593/2025). En modo sombra no se envían avisos públicos; el correo de confirmación sí se envía.
        </small>
      </section>

      <p class="bm-sub" style="margin-top: 0.6rem;">
        Feeds abiertos:
        <a href="/api/alerts.cap.xml" target="_blank" rel="noopener">CAP 1.2 XML</a> ·
        <a href="/api/alerts.rss" target="_blank" rel="noopener">RSS 2.0</a> ·
        <a href="/api/alerts.json" target="_blank" rel="noopener">JSON</a>
      </p>
    </div>
  </div>
{/if}
