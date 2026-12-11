<script>
  import { PY_DEPARTMENTS } from "./departments.js";

  let {
    open = false,
    onClose = () => {},
  } = $props();

  const HAZARDS = [
    { id: "granizo", label: "🧊 Granizo" },
    { id: "raudal", label: "🌊 Raudal" },
    { id: "viento_fuerte", label: "💨 Viento fuerte" },
    { id: "tormenta", label: "⛈ Tormenta" },
    { id: "sin_energia", label: "⚡ Corte ANDE" },
  ];

  let deptId = $state("CEN");
  let hazard = $state("tormenta");
  let note = $state("");
  let statusMsg = $state("");
  let reports = $state([]);

  async function loadReports() {
    try {
      const res = await fetch("/api/reports");
      if (res.ok) reports = await res.json();
    } catch { /* offline */ }
  }

  $effect(() => {
    if (open) loadReports();
  });

  async function submit() {
    statusMsg = "Enviando...";
    try {
      const res = await fetch("/api/reports", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ dept_id: deptId, hazard, note }),
      });
      if (res.ok) {
        const created = await res.json();
        reports = [created, ...reports].slice(0, 15);
        note = "";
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
        <div class="al-prev-tag">Últimos reportes archivados ({reports.length})</div>
        {#if reports.length === 0}
          <p class="bm-sub">Sin reportes recientes en esta sesión.</p>
        {:else}
          {#each reports as r}
            <div class="rep-item">
              <strong>{r.dept_id} · {r.hazard}</strong>
              <span>{r.note || "Sin descripción"} · <small>{r.timestamp_utc}</small></span>
            </div>
          {/each}
        {/if}
      </div>
    </div>
  </div>
{/if}
