<script>
  import { PY_DEPARTMENTS } from "./departments.js";
  import { sampleGridValue, severityColor } from "./geo.js";

  let {
    open = false,
    mvpData = null,
    activeHourIdx = 0,
    onClose = () => {},
    onSelectDepartment = (_dept) => {},
    onSelectHourIdx = (_idx) => {},
  } = $props();

  let pinnedId = $state(
    (typeof localStorage !== "undefined" && localStorage.getItem("ara_pinned_dept")) || "CEN"
  );

  function setPinned(id) {
    pinnedId = id;
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("ara_pinned_dept", id);
    }
  }

  // Subset of 6 key windows for clean mobile columns (+0h, +3h, +6h, +12h, +18h, +24h)
  const WINDOW_INDICES = [0, 3, 4, 5, 6, 7];

  function dominantHazard(cell) {
    const candidates = [
      { key: "wind_gust", ico: "💨", label: "Viento" },
      { key: "storm", ico: "⛈", label: "Tormenta" },
      { key: "rain", ico: "🌧", label: "Lluvia" },
      { key: "flash_flood", ico: "🌊", label: "Raudal" },
      { key: "hail_proxy", ico: "🧊", label: "Granizo*" },
    ];
    let best = candidates[0];
    let bestVal = -1;
    for (const c of candidates) {
      const v = cell[c.key] ?? 0;
      if (v > bestVal) {
        bestVal = v;
        best = c;
      }
    }
    return { ...best, val: bestVal };
  }

  function cellSummary(dept, h) {
    if (!mvpData) return { maxVal: 0, ico: "·", label: "-", rain: 0, wind: 0, storm: 0 };
    const f = mvpData.frames[String(h)];
    const grid = mvpData.meta.grid;
    const rain = sampleGridValue(f.rain, grid, dept.lon, dept.lat);
    const storm = sampleGridValue(f.storm, grid, dept.lon, dept.lat);
    const wind_gust = sampleGridValue(f.wind_gust, grid, dept.lon, dept.lat);
    const hail_proxy = sampleGridValue(f.hail_proxy, grid, dept.lon, dept.lat);
    const flash_flood = sampleGridValue(f.flash_flood, grid, dept.lon, dept.lat);
    const dom = dominantHazard({ rain, storm, wind_gust, hail_proxy, flash_flood });
    return {
      maxVal: Math.max(rain, storm, wind_gust, flash_flood),
      ico: dom.ico,
      label: dom.label,
      rain,
      wind: wind_gust,
      storm,
    };
  }

  const rows = $derived.by(() => {
    if (!mvpData) return [];
    const hours = mvpData.meta.forecast_hours;
    return PY_DEPARTMENTS.map((dept) => {
      const cells = WINDOW_INDICES.map((idx) => {
        const h = hours[idx] ?? 0;
        return { idx, h, ...cellSummary(dept, h) };
      });
      let peak = cells[0];
      for (const c of cells) if (c.maxVal > peak.maxVal) peak = c;
      return { dept, cells, peak };
    });
  });

  const pinnedRow = $derived(rows.find((r) => r.dept.id === pinnedId) || rows[0] || null);
</script>

{#if open}
  <div class="bulletin-backdrop" role="dialog" aria-modal="true" aria-label="Boletín por departamento">
    <div class="bulletin-modal">
      <header class="bm-head">
        <div>
          <h2>📋 Boletín por Departamento</h2>
          <p class="bm-sub">
            Matriz sincronizada (Paraguay) ·
            <a href="https://www.meteorologia.gov.py/boletin-especial/" target="_blank" rel="noopener noreferrer">
              Ver oficial DMH-DINAC ↗
            </a>
          </p>
        </div>
        <button class="sheet-close" onclick={onClose} aria-label="Cerrar boletín">✕</button>
      </header>

      {#if pinnedRow}
        <section class="bm-pinned" style="border-left: 4px solid {severityColor(pinnedRow.peak.maxVal)}">
          <div class="bm-pin-top">
            <label class="bm-select-wrap">
              <span>Mi depto:</span>
              <select value={pinnedId} onchange={(e) => setPinned(e.currentTarget.value)}>
                {#each PY_DEPARTMENTS as d}
                  <option value={d.id}>{d.name}</option>
                {/each}
              </select>
            </label>
            <button class="bm-jump-btn" onclick={() => onSelectDepartment(pinnedRow.dept)}>
              Ir al mapa →
            </button>
          </div>
          <div class="bm-pin-body">
            <strong>
              Pico en {pinnedRow.dept.name}: {Math.round(pinnedRow.peak.maxVal * 100)}% (+{pinnedRow.peak.h}h)
            </strong>
            <span>
              Fenómeno dominante: {pinnedRow.peak.ico} {pinnedRow.peak.label} · Lluvia {Math.round(pinnedRow.peak.rain * 100)}% · Viento {Math.round(pinnedRow.peak.wind * 100)}%
            </span>
          </div>
        </section>
      {/if}

      <div class="bm-legend">
        <span><i style="background:#22c55e"></i>Bajo (&lt;30%)</span>
        <span><i style="background:#eab308"></i>Amarillo (30–54%)</span>
        <span><i style="background:#f97316"></i>Naranja (55–74%)</span>
        <span><i style="background:#ef4444"></i>Rojo (≥75%)</span>
      </div>

      <div class="bm-table-wrap">
        <table class="bm-table">
          <thead>
            <tr>
              <th>Sector (tocar = mapa)</th>
              {#if mvpData}
                {#each WINDOW_INDICES as idx}
                  {@const h = mvpData.meta.forecast_hours[idx]}
                  <th>
                    <button
                      class="bm-hr-btn"
                      class:active={activeHourIdx === idx}
                      onclick={() => onSelectHourIdx(idx)}
                      title="Sincronizar mapa a +{h}h"
                    >
                      +{h}h
                    </button>
                  </th>
                {/each}
              {/if}
            </tr>
          </thead>
          <tbody>
            {#each rows as r}
              <tr class:pinned={r.dept.id === pinnedId}>
                <td>
                  <button class="bm-dept-btn" onclick={() => onSelectDepartment(r.dept)}>
                    <span class="bm-dname">{r.dept.name}</span>
                    <span class="bm-dreg">{r.dept.region}</span>
                  </button>
                </td>
                {#each r.cells as c}
                  {@const col = severityColor(c.maxVal)}
                  {@const pct = Math.round(c.maxVal * 100)}
                  <td>
                    <button
                      class="bm-cell"
                      style="background: {col}26; border-color: {col}; color: #f8fafc;"
                      onclick={() => {
                        onSelectHourIdx(c.idx);
                        onSelectDepartment(r.dept);
                      }}
                      title="{r.dept.name} +{c.h}h: {pct}% ({c.label})"
                    >
                      <span class="bm-ico">{c.ico}</span>
                      <span class="bm-pct">{pct}%</span>
                    </button>
                  </td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <footer class="bm-foot">
        Vista experimental derivada de la grilla horaria (sin radar DMH desde mayo 2026). No reemplaza los boletines oficiales de la DMH-DINAC.
      </footer>
    </div>
  </div>
{/if}
