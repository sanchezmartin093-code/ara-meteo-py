<script>
  import { samplePhysicalValueOptional } from "./geo.js";
  import DataStateNote from "./DataStateNote.svelte";

  let {
    open = false,
    det = null,
    ens = null,
    point = { lon: -57.635, lat: -25.282, label: "Asunción" },
    onClose = () => {},
  } = $props();

  let leadIdx = $state(0);

  const leads = $derived(
    (ens?.leads ?? []).slice().sort((a, b) => a.lead_min - b.lead_min)
  );
  const grid = $derived(ens?.target_grid ?? null);
  const lead = $derived(leads[Math.min(leadIdx, Math.max(0, leads.length - 1))] ?? null);

  const p10 = $derived(
    lead && grid ? samplePhysicalValueOptional(lead.bt_p10_c, grid, point.lon, point.lat) : null
  );
  const p50 = $derived(
    lead && grid ? samplePhysicalValueOptional(lead.bt_p50_c, grid, point.lon, point.lat) : null
  );
  const p90 = $derived(
    lead && grid ? samplePhysicalValueOptional(lead.bt_p90_c, grid, point.lon, point.lat) : null
  );
  const pCold = $derived(
    lead && grid ? samplePhysicalValueOptional(lead.p_cold_cloud, grid, point.lon, point.lat) : null
  );
  const pGlm = $derived(
    lead && grid ? samplePhysicalValueOptional(lead.p_glm_gt1, grid, point.lon, point.lat) : null
  );

  const series = $derived(
    leads.map((item) => ({
      lead: item.lead_min,
      p50: grid ? samplePhysicalValueOptional(item.bt_p50_c, grid, point.lon, point.lat) : null,
      p10: grid ? samplePhysicalValueOptional(item.bt_p10_c, grid, point.lon, point.lat) : null,
      p90: grid ? samplePhysicalValueOptional(item.bt_p90_c, grid, point.lon, point.lat) : null,
      pCold: grid ? samplePhysicalValueOptional(item.p_cold_cloud, grid, point.lon, point.lat) : null,
    }))
  );

  const motion = $derived(ens?.motion ?? det?.motion ?? null);
  const motionSource = $derived(
    motion?.base_source ?? (motion?.candidates?.blend?.usable ? "blend" : "N/D")
  );
  const motionSpeed = $derived.by(() => {
    if (motion?.base_speed_kmh != null) return motion.base_speed_kmh;
    const u = motion?.candidates?.blend?.u_kmh;
    const v = motion?.candidates?.blend?.v_kmh;
    if (Number.isFinite(u) && Number.isFinite(v)) return Math.hypot(u, v);
    return null;
  });
  const motionDirection = $derived(motion?.base_dir_to_deg ?? motion?.dir_to_deg ?? null);
  const alignment = $derived(motion?.alignment_to_steering_deg ?? null);

  const sensorMask = $derived(ens?.quality?.sensor_mask ?? det?.quality?.sensor_mask ?? {});
  const sensorsOn = $derived(Object.values(sensorMask).filter(Boolean).length);
  const sensorsTotal = $derived(Object.keys(sensorMask).length);
  const qcStatus = $derived(ens?.qc_status ?? det?.qc_status ?? "unavailable");
  const calibrationNote = $derived(ens?.quality?.calibration_note ?? "");

  function fmt(value, digits = 1, suffix = "") {
    if (value == null || !Number.isFinite(value)) return "N/D";
    return `${value.toFixed(digits)}${suffix}`;
  }

  function pct(value) {
    if (value == null || !Number.isFinite(value)) return "N/D";
    return `${Math.round(value * 100)}%`;
  }

  function pyTime(iso) {
    if (!iso) return "—";
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return "—";
    return date.toLocaleTimeString("es-PY", {
      hour: "2-digit",
      minute: "2-digit",
      timeZone: "America/Asuncion",
    });
  }
</script>

{#if open}
  <div
    class="bulletin-backdrop"
    role="presentation"
    onclick={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}
  >
    <div class="bulletin-modal" role="dialog" aria-modal="true" aria-label="Nowcast de corto plazo 0 a 60 minutos">
      <header class="bm-head">
        <div>
          <h2>⏱ Ahora (0–60 min)</h2>
          <p class="bm-sub">
            Nowcast de corto plazo · {point.label} · experimental, no calibrado
          </p>
        </div>
        <button class="sheet-close" onclick={onClose} aria-label="Cerrar nowcast de corto plazo">✕</button>
      </header>

      {#if !ens || !leads.length}
        <DataStateNote
          kind="pending"
          title="Nowcast de corto plazo pendiente"
          detail="Requiere el servidor API y los artefactos deterministic_nowcast.json y short_range_ensemble.json. No mostramos valores hasta que existan."
        />
      {:else}
        <div class="bm-tabs" role="tablist" aria-label="Minutos de anticipación">
          {#each leads as item, index}
            <button
              class="bm-tab"
              class:active={index === leadIdx}
              role="tab"
              aria-selected={index === leadIdx}
              onclick={() => (leadIdx = index)}
            >
              +{item.lead_min} min
            </button>
          {/each}
        </div>

        <p class="bm-sub" style="margin:0.3rem 0 0;">
          Válido {pyTime(lead?.valid_utc)} PY · movimiento {motionSource}
          {#if motionSpeed != null}· {fmt(motionSpeed, 0, " km/h")}{/if}
          {#if motionDirection != null}· hacia {fmt(motionDirection, 0, "°")}{/if}
        </p>

        <div class="verif-grid" style="margin-top:0.5rem;">
          <div class="hm-cell">
            <span class="hm-k">Nube fría p50</span>
            <span class="hm-v" style="color:var(--accent)">{fmt(p50, 1, " °C")}</span>
          </div>
          <div class="hm-cell">
            <span class="hm-k">Banda p10–p90</span>
            <span class="hm-v" style="color:#a78bfa">{fmt(p10, 1)} a {fmt(p90, 1)} °C</span>
          </div>
          <div class="hm-cell">
            <span class="hm-k">Prob. nube fría ≤ −35 °C</span>
            <span class="hm-v" style="color:#f59e0b">{pct(pCold)}</span>
          </div>
          <div class="hm-cell">
            <span class="hm-k">Rayos (p90)</span>
            <span class="hm-v" style="color:#fde047">{fmt(pGlm, 1)}</span>
          </div>
        </div>

        <div class="bm-specs" style="margin-top:0.55rem;">
          <div class="bm-spec-row">
            <span>QC del ensamble:</span>
            <span
              class="bm-tag"
              style={`border-color:${qcStatus === "ok" ? "#22c55e" : qcStatus === "degraded" ? "#eab308" : "#ef4444"}`}
            >{qcStatus}</span>
          </div>
          <div class="bm-spec-row">
            <span>Sensores usables:</span>
            <span class="bm-tag" style="border-color:var(--accent)">{sensorsOn}/{sensorsTotal}</span>
          </div>
          {#if alignment != null}
            <div class="bm-spec-row">
              <span>Alineación con steering:</span>
              <span class="bm-tag" style="border-color:#a78bfa">{fmt(alignment, 0, "°")}</span>
            </div>
          {/if}
          {#if lead?.summary}
            <div class="bm-spec-row">
              <span>Área con P(nube fría) ≥ 50%:</span>
              <span class="bm-tag" style="border-color:#f59e0b">{pct(lead.summary["area_fraction_p_cold_ge_0.5"])}</span>
            </div>
            <div class="bm-spec-row">
              <span>Spread medio del ensamble:</span>
              <span class="bm-tag" style="border-color:var(--accent)">{fmt(lead.summary.mean_bt_spread_c, 1, " °C")}</span>
            </div>
          {/if}
        </div>

        <div style="margin-top:0.7rem;overflow-x:auto;">
          <table class="nowcast-table" aria-label="Evolución del nowcast en el punto seleccionado">
            <thead>
              <tr>
                <th>Anticipación</th>
                <th>p10</th>
                <th>p50</th>
                <th>p90</th>
                <th>P(nube fría)</th>
              </tr>
            </thead>
            <tbody>
              {#each series as row}
                <tr class:active={row.lead === lead?.lead_min}>
                  <td>+{row.lead} min</td>
                  <td>{fmt(row.p10, 1)} °C</td>
                  <td>{fmt(row.p50, 1)} °C</td>
                  <td>{fmt(row.p90, 1)} °C</td>
                  <td>{pct(row.pCold)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>

        <p class="al-impact-note" style="margin-top:0.7rem;">
          El ensamble solo perturba el movimiento de las células; no calibra la
          probabilidad ni modela crecimiento o disipación. No emite avisos.
          Nube fría = BT C13 ≤ −35 °C.
          {#if calibrationNote}
            <br />{calibrationNote}
          {/if}
        </p>
      {/if}
    </div>
  </div>
{/if}
