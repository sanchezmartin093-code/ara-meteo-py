<script>
  import { PY_DEPARTMENTS } from "./departments.js";
  import { STATIC_MODE } from "./mode.js";

  let {
    open = false,
    initialDept = null,
    initialNote = "",
    initialCoords = null,
    onClose = () => {},
  } = $props();

  const HAZARDS = [
    { id: "granizo", label: "🧊 Granizo" },
    { id: "raudal", label: "🌊 Raudal" },
    { id: "viento_fuerte", label: "💨 Viento fuerte" },
    { id: "tormenta", label: "⛈ Tormenta" },
    { id: "arbol_caido", label: "🌳 Árbol caído" },
    { id: "sin_energia", label: "⚡ Corte ANDE" },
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
  let wasOpen = false;

  async function loadReports() {
    if (STATIC_MODE) return;
    try {
      const res = await fetch("/api/reports");
      if (res.ok) reports = await res.json();
    } catch { /* offline */ }
  }

  $effect(() => {
    if (open && !wasOpen) {
      deptId = initialDept || "CEN";
      note = initialNote || "";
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
      loadReports();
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
    try {
      const res = await fetch("/api/reports", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          dept_id: deptId,
          locality,
          hazard,
          severity,
          water_depth_cm: hazard === "raudal" && waterDepth > 0 ? waterDepth : null,
          impassable: hazard === "raudal" ? impassable : false,
          note,
          lat: approxCoords?.lat ?? null,
          lon: approxCoords?.lon ?? null,
        }),
      });
      if (res.ok) {
        const created = await res.json();
        reports = [created, ...reports].slice(0, 15);
        note = "";
        locality = "";
        waterDepth = 0;
        impassable = false;
        statusMsg = `Reporte archivado (${created.id}) para verificación ESWD.`;
        return;
      }
    } catch { /* offline */ }
    statusMsg = "No se pudo conectar al servidor.";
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
          <span class="al-saved">{statusMsg}</span>
        {/if}
      </div>

      <div class="rep-list">
        <div class="al-prev-tag">
          Últimos reportes archivados ({reports.length}) ·
          <a href="/api/reports?format=csv" target="_blank" rel="noopener" style="color:#38bdf8;text-decoration:underline;">CSV</a> ·
          <a href="/api/reports?format=geojson" target="_blank" rel="noopener" style="color:#38bdf8;text-decoration:underline;">GeoJSON</a>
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
    </div>
  </div>
{/if}
