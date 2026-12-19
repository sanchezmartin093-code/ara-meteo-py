<script>
  import { onMount, onDestroy } from "svelte";
  import { PY_DEPARTMENTS } from "./departments.js";
  import { STATIC_MODE } from "./mode.js";

  let {
    open = false,
    initialDept = null,
    initialNote = "",
    initialCoords = null,
    initialHazard = null,
    onClose = () => {},
  } = $props();

  const HAZARDS = [
    { id: "granizo", label: "Granizo" },
    { id: "raudal", label: "Raudal" },
    { id: "sin_raudal", label: "Sin raudal (transitable)" },
    { id: "viento_fuerte", label: "Viento fuerte" },
    { id: "tormenta", label: "Tormenta" },
    { id: "arbol_caido", label: "Árbol caído" },
    { id: "sin_energia", label: "Corte ANDE" },
  ];

  const SEVERITIES = [
    { id: "leve", label: "Leve" },
    { id: "moderado", label: "Moderado" },
    { id: "severo", label: "Severo" },
  ];

  let deptId = $state("CEN");
  let locality = $state("");
  let hazard = $state("tormenta");
  let severity = $state("moderado");
  let waterDepth = $state(0);
  let impassable = $state(false);
  let note = $state("");
  let shareApproxGeo = $state(false);
  let approxCoords = $state(null);
  let statusMsg = $state("");
  let reports = $state([]);
  let pendingCount = $state(0);
  let moderationOpen = $state(false);
  let adminToken = $state("");
  let moderationMsg = $state("");
  let moderationReports = $state([]);
  let wasOpen = false;
  const QUEUE_KEY = "ara_pending_reports_v1";

  function readQueue() {
    try {
      const raw = typeof localStorage !== "undefined" ? localStorage.getItem(QUEUE_KEY) : null;
      const parsed = raw ? JSON.parse(raw) : [];
      return Array.isArray(parsed) ? parsed : [];
    } catch {
      return [];
    }
  }

  function writeQueue(queue) {
    try {
      if (typeof localStorage !== "undefined") {
        localStorage.setItem(QUEUE_KEY, JSON.stringify(queue.slice(-20)));
      }
    } catch { /* private mode */ }
    pendingCount = queue.length;
  }

  async function postReport(payload) {
    const res = await fetch("/api/reports", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!res.ok) {
      const err = new Error(`http_${res.status}`);
      err.status = res.status;
      throw err;
    }
    return res.json();
  }

  async function flushQueue() {
    if (STATIC_MODE || typeof navigator === "undefined" || navigator.onLine === false) return;
    const queue = readQueue();
    if (!queue.length) {
      pendingCount = 0;
      return;
    }
    const left = [];
    let sent = 0;
    for (const item of queue) {
      try {
        const created = await postReport(item);
        reports = [created, ...reports].slice(0, 15);
        sent += 1;
      } catch (err) {
        // Drop permanently invalid payloads; retry network/5xx/429 later.
        if (err?.status && err.status >= 400 && err.status < 500 && err.status !== 429) continue;
        left.push(item);
      }
    }
    writeQueue(left);
    if (sent > 0) statusMsg = `Se enviaron ${sent} reporte(s) guardados sin conexión.`;
    else if (left.length) statusMsg = "Hay reportes esperando conexión.";
  }

  async function loadReports() {
    if (STATIC_MODE) return;
    try {
      const res = await fetch("/api/reports");
      if (res.ok) reports = await res.json();
    } catch { /* offline */ }
  }

  function handleOnline() {
    void flushQueue();
  }

  onMount(() => {
    pendingCount = readQueue().length;
    if (typeof window !== "undefined") window.addEventListener("online", handleOnline);
    void flushQueue();
  });

  onDestroy(() => {
    if (typeof window !== "undefined") window.removeEventListener("online", handleOnline);
  });

  async function loadPendingModeration() {
    if (STATIC_MODE) {
      moderationMsg = "Modo demo: la moderación requiere servidor API.";
      return;
    }
    const token = adminToken.trim();
    if (!token) {
      moderationMsg = "Ingresá el token de administración.";
      return;
    }
    moderationMsg = "Cargando pendientes...";
    try {
      const res = await fetch("/api/reports?status=pending", {
        headers: { Authorization: `Bearer ${token}` },
      });
      if (res.status === 401 || res.status === 403) {
        moderationMsg = "Token inválido o sin permiso.";
        return;
      }
      if (!res.ok) {
        moderationMsg = "No se pudieron cargar los reportes pendientes.";
        return;
      }
      moderationReports = await res.json();
      moderationMsg = `${moderationReports.length} reporte(s) pendiente(s).`;
    } catch {
      moderationMsg = "Sin conexión al servidor.";
    }
  }

  async function moderate(id, nextStatus) {
    const token = adminToken.trim();
    if (!token) return;
    moderationMsg = "Guardando moderación...";
    try {
      const res = await fetch(`/api/reports/${encodeURIComponent(id)}/moderate`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${token}`,
        },
        body: JSON.stringify({ status: nextStatus }),
      });
      if (!res.ok) {
        moderationMsg = res.status === 401 || res.status === 403
          ? "Token inválido o sin permiso."
          : "No se pudo moderar el reporte.";
        return;
      }
      moderationReports = moderationReports.filter((r) => r.id !== id);
      moderationMsg = `Reporte ${nextStatus === "accepted" ? "aceptado" : "rechazado"}.`;
      void loadReports();
    } catch {
      moderationMsg = "Sin conexión al servidor.";
    }
  }

  $effect(() => {
    if (open && !wasOpen) {
      deptId = initialDept || "CEN";
      note = initialNote || "";
      if (initialHazard && HAZARDS.some((h) => h.id === initialHazard)) {
        hazard = initialHazard;
      }
      if (initialCoords && Number.isFinite(initialCoords.lat) && Number.isFinite(initialCoords.lon)) {
        approxCoords = {
          lat: Math.round(initialCoords.lat * 100) / 100,
          lon: Math.round(initialCoords.lon * 100) / 100,
        };
        shareApproxGeo = true;
      } else {
        approxCoords = null;
        shareApproxGeo = false;
      }
      statusMsg = "";
      pendingCount = readQueue().length;
      loadReports();
      void flushQueue();
    }
    wasOpen = open;
  });

  function toggleApproxGeo() {
    if (shareApproxGeo) {
      shareApproxGeo = false;
      approxCoords = null;
      return;
    }
    if (typeof navigator === "undefined" || !navigator.geolocation) {
      statusMsg = "Geolocalización no disponible en este navegador.";
      return;
    }
    statusMsg = "Obteniendo zona aproximada (~1 km)...";
    navigator.geolocation.getCurrentPosition(
      (pos) => {
        approxCoords = {
          lat: Math.round(pos.coords.latitude * 100) / 100,
          lon: Math.round(pos.coords.longitude * 100) / 100,
        };
        shareApproxGeo = true;
        statusMsg = "Zona aproximada lista (~1.1 km, sin GPS exacto).";
      },
      () => {
        statusMsg = "No se pudo obtener ubicación (opcional).";
      },
      { enableHighAccuracy: false, timeout: 6000 }
    );
  }

  async function submit() {
    if (STATIC_MODE) {
      statusMsg = "Modo demo: el envío de reportes requiere el servidor API.";
      return;
    }
    statusMsg = "Enviando...";
    const payload = {
      dept_id: deptId,
      locality,
      hazard,
      severity,
      water_depth_cm: hazard === "raudal" && waterDepth > 0 ? waterDepth : null,
      impassable: hazard === "raudal" ? impassable : false,
      note,
      lat: approxCoords?.lat ?? null,
      lon: approxCoords?.lon ?? null,
    };
    try {
      const created = await postReport(payload);
      reports = [created, ...reports].slice(0, 15);
      note = "";
      locality = "";
      waterDepth = 0;
      impassable = false;
      statusMsg = `Reporte archivado (${created.id}) para verificación ESWD.`;
      return;
    } catch (err) {
      if (!err?.status || err.status >= 500 || err.status === 429) {
        const queue = readQueue();
        queue.push(payload);
        writeQueue(queue);
        statusMsg = `Reporte guardado en cola local (${queue.length}). Se enviará al recuperar conexión.`;
        return;
      }
      statusMsg = "El servidor rechazó el reporte. Revisá los campos e intentá de nuevo.";
    }
  }
</script>

{#if open}
  <div class="bulletin-backdrop" role="dialog" aria-modal="true" aria-label="Reporte ciudadano tipo ESWD">
    <div class="bulletin-modal">
      <header class="bm-head">
        <div>
          <h2>📸 Reporte Ciudadano (ESWD)</h2>
          <p class="bm-sub">Evidencia de campo sin datos personales para verificar alertas y granizo sin radar.</p>
        </div>
        <button class="sheet-close" onclick={onClose} aria-label="Cerrar reporte">✕</button>
      </header>

      <div class="rep-intro" role="note">
        <strong>Reportá solo lo que observás:</strong> granizo, calle anegada, ráfaga fuerte,
        árbol caído o corte de ANDE. <strong>Primero ponete a resguardo</strong>; no incluyas
        nombres, patentes ni direcciones exactas. Tu aviso ayuda a verificar el pronóstico sin radar.
      </div>

      <div class="al-form">
        <label class="al-row">
          <span>Departamento</span>
          <select bind:value={deptId}>
            {#each PY_DEPARTMENTS as d}
              <option value={d.id}>{d.name}</option>
            {/each}
          </select>
        </label>

        <label class="al-row">
          <span>Ciudad / Barrio (opcional)</span>
          <input
            class="rep-input"
            type="text"
            maxlength="64"
            placeholder="Ej. Luque Centro, Villa Morra"
            bind:value={locality}
          />
        </label>

        <div class="bm-tabs">
          {#each HAZARDS as h}
            <button
              class="bm-tab"
              class:active={hazard === h.id}
              onclick={() => (hazard = h.id)}
            >
              {h.label}
            </button>
          {/each}
        </div>

        <div class="bm-tabs">
          {#each SEVERITIES as s}
            <button
              class="bm-tab"
              class:active={severity === s.id}
              onclick={() => (severity = s.id)}
            >
              Severidad: {s.label}
            </button>
          {/each}
          <button
            class="bm-tab"
            class:active={shareApproxGeo}
            onclick={toggleApproxGeo}
            type="button"
          >
            {shareApproxGeo ? "📍 Zona ~1km adjunta" : "📍 Adjuntar zona (~1km)"}
          </button>
        </div>

        {#if hazard === "raudal"}
          <label class="al-row">
            <span>Profundidad estimada del agua (cm, opcional)</span>
            <input
              class="rep-input"
              type="number"
              min="0"
              max="300"
              step="5"
              bind:value={waterDepth}
            />
          </label>
          <label class="al-row">
            <span>
              <input type="checkbox" bind:checked={impassable} />
              Cruce intransitable / vehículo detenido o arrastrado
            </span>
          </label>
        {/if}

        <input
          class="rep-input"
          type="text"
          maxlength="140"
          placeholder="Detalle corto (ej. granizo 1 cm en Luque, raudal en España)"
          bind:value={note}
        />

        <button class="bm-jump-btn" onclick={submit}>Enviar reporte de campo</button>
        {#if statusMsg}
          <span class="al-saved" aria-live="polite">{statusMsg}</span>
        {/if}
        {#if pendingCount > 0}
          <span class="rep-pending">⏳ {pendingCount} reporte(s) en cola local esperando conexión.</span>
        {/if}
      </div>

      <div class="rep-list">
        <div class="al-prev-tag">
          Últimos reportes archivados ({reports.length}) ·
          <a href="/api/reports?format=csv" target="_blank" rel="noopener" style="color:var(--accent);text-decoration:underline;">CSV</a> ·
          <a href="/api/reports?format=geojson" target="_blank" rel="noopener" style="color:var(--accent);text-decoration:underline;">GeoJSON</a>
        </div>
        {#if reports.length === 0}
          <p class="bm-sub">Sin reportes recientes en esta sesión.</p>
        {:else}
          {#each reports as r}
            <div class="rep-item">
              <strong>{r.dept_id}{r.locality ? ` (${r.locality})` : ""} · {r.hazard} · {r.severity || "moderado"}</strong>
              <span>
                {r.note || "Sin descripción"}
                {#if r.water_depth_cm} · {r.water_depth_cm} cm{/if}
                {#if r.impassable} · intransitable{/if}
                · <small>{r.timestamp_utc}</small>
              </span>
            </div>
          {/each}
        {/if}
      </div>

      <section class="rep-moderation" aria-label="Moderación de reportes">
        <button
          type="button"
          class="drawer-nav-btn"
          onclick={() => (moderationOpen = !moderationOpen)}
          aria-expanded={moderationOpen}
        >
          <span>🛡 Moderación de reportes (operador)</span>
          <span>{moderationOpen ? "▾" : "▸"}</span>
        </button>
        {#if moderationOpen}
          <div class="rep-mod-body">
            <label class="al-row">
              <span>Token de administración (no se guarda)</span>
              <input
                class="rep-input"
                type="password"
                autocomplete="off"
                bind:value={adminToken}
                placeholder="ARA_ADMIN_TOKEN"
              />
            </label>
            <button class="bm-tab" type="button" onclick={loadPendingModeration}>
              Cargar pendientes
            </button>
            {#if moderationMsg}
              <span class="al-saved" aria-live="polite">{moderationMsg}</span>
            {/if}
            {#each moderationReports as r (r.id)}
              <div class="rep-mod-item">
                <strong>{r.dept_id}{r.locality ? ` (${r.locality})` : ""} · {r.hazard} · {r.severity}</strong>
                <span>{r.note || "Sin descripción"} · <small>{r.timestamp_utc}</small></span>
                <div class="bm-tabs">
                  <button class="bm-tab" type="button" onclick={() => moderate(r.id, "accepted")}>
                    ✅ Aceptar
                  </button>
                  <button class="bm-tab" type="button" onclick={() => moderate(r.id, "rejected")}>
                    ❌ Rechazar
                  </button>
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </section>
    </div>
  </div>
{/if}
