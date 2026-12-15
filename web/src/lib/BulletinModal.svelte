<script>
  import { PY_DEPARTMENTS, PY_DISTRICTS } from "./departments.js";
  import { activePlace, savePlace } from "./savedPlaces.js";
  import { formatAsuncionHour, getBestGridForPoint, sampleGridValue, samplePhysicalValue, severityColor } from "./geo.js";

  let {
    open = false,
    mvpData = null,
    sources = [],
    activeHourIdx = 0,
    onClose = () => {},
    onSelectDepartment = (_dept) => {},
    onSelectHourIdx = (_idx) => {},
  } = $props();

  let scopeMode = $state("depts"); // "depts" | "districts"

  let pinnedId = $state(
    activePlace()?.deptId ||
    (typeof localStorage !== "undefined" && localStorage.getItem("ara_pinned_dept")) ||
    "CEN"
  );
  let metric = $state("all"); // all | rain | wind_gust | hail_proxy | storm | flash_flood

  const METRIC_TABS = [
    { id: "all", label: "General", ico: "🧭" },
    { id: "rain", label: "Lluvia", ico: "🌧" },
    { id: "wind_gust", label: "Vientos", ico: "💨" },
    { id: "hail_proxy", label: "Granizo*", ico: "🧊" },
    { id: "storm", label: "Rayos", ico: "⛈" },
    { id: "flash_flood", label: "Raudal", ico: "🌊" },
  ];

  function setPinned(id) {
    pinnedId = id;
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("ara_pinned_dept", id);
    }
    const dept = PY_DEPARTMENTS.find((d) => d.id === id);
    if (dept) savePlace({ id: `dept-${dept.id}`, label: dept.name, deptId: dept.id });
  }

  const windowIndices = $derived.by(() => {
    const n = mvpData?.meta?.forecast_hours?.length ?? 0;
    if (n <= 6) return Array.from({ length: n }, (_, i) => i);
    const picks = [0, 0.16, 0.33, 0.55, 0.78, 1].map((f) => Math.round(f * (n - 1)));
    return [...new Set(picks)];
  });

  function dominantHazard(cell) {
    const candidates = [
      { key: "wind_gust", ico: "💨", label: "Viento" },
      { key: "storm", ico: "⛈", label: "Rayos" },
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
    if (!mvpData) {
      return { val: 0, maxVal: 0, ico: "·", label: "-", rain: 0, wind_gust: 0, hail_proxy: 0, storm: 0, flash_flood: 0 };
    }
    const { grid, frame: f } = getBestGridForPoint(mvpData, h, dept.lon, dept.lat);
    if (!f || !grid) {
      return { val: 0, maxVal: 0, ico: "·", label: "…", rain: 0, wind_gust: 0, hail_proxy: 0, storm: 0, flash_flood: 0 };
    }
    const rain = sampleGridValue(f.rain, grid, dept.lon, dept.lat);
    const storm = sampleGridValue(f.storm, grid, dept.lon, dept.lat);
    const wind_gust = sampleGridValue(f.wind_gust, grid, dept.lon, dept.lat);
    const hail_proxy = sampleGridValue(f.hail_proxy, grid, dept.lon, dept.lat);
    const flash_flood = sampleGridValue(f.flash_flood, grid, dept.lon, dept.lat);
    const rain_mmh = f.rain_mmh ? samplePhysicalValue(f.rain_mmh, grid, dept.lon, dept.lat) : null;
    const gust_kmh = f.gust_kmh ? samplePhysicalValue(f.gust_kmh, grid, dept.lon, dept.lat) : null;
    const cape_jkg = f.cape_jkg ? samplePhysicalValue(f.cape_jkg, grid, dept.lon, dept.lat) : null;
    const all = { rain, storm, wind_gust, hail_proxy, flash_flood };
    const dom = dominantHazard(all);
    const maxVal = Math.max(rain, storm, wind_gust, flash_flood);
    const tab = METRIC_TABS.find((t) => t.id === metric);
    const val = metric === "all" ? maxVal : (all[metric] ?? 0);
    return {
      val,
      maxVal,
      ico: metric === "all" ? dom.ico : (tab?.ico ?? "·"),
      label: metric === "all" ? dom.label : (tab?.label ?? "-"),
      rain_mmh,
      gust_kmh,
      cape_jkg,
      ...all,
    };
  }

  const activePlaces = $derived(
    scopeMode === "districts"
      ? PY_DISTRICTS.map((d) => ({ id: d.id, name: d.label.split(",")[0], region: d.region, lon: d.lon, lat: d.lat }))
      : PY_DEPARTMENTS
  );

  const rows = $derived.by(() => {
    if (!mvpData) return [];
    const hours = mvpData.meta.forecast_hours;
    return activePlaces.map((dept) => {
      const cells = windowIndices.map((idx) => {
        const h = hours[idx] ?? 0;
        return { idx, h, ...cellSummary(dept, h) };
      });
      let peak = cells[0];
      let maxRain = 0, maxWind = 0, maxHail = 0, maxStorm = 0;
      let peakRainMmh = null, peakGustKmh = null, peakCape = null;
      for (const c of cells) {
        if (c.val > peak.val) peak = c;
        if (c.rain > maxRain) maxRain = c.rain;
        if (c.wind_gust > maxWind) maxWind = c.wind_gust;
        if (c.hail_proxy > maxHail) maxHail = c.hail_proxy;
        if (c.storm > maxStorm) maxStorm = c.storm;
        if (c.rain_mmh != null && (peakRainMmh == null || c.rain_mmh > peakRainMmh)) peakRainMmh = c.rain_mmh;
        if (c.gust_kmh != null && (peakGustKmh == null || c.gust_kmh > peakGustKmh)) peakGustKmh = c.gust_kmh;
        if (c.cape_jkg != null && (peakCape == null || c.cape_jkg > peakCape)) peakCape = c.cape_jkg;
      }
      return { dept, cells, peak, maxRain, maxWind, maxHail, maxStorm, peakRainMmh, peakGustKmh, peakCape };
    });
  });

  const pinnedRow = $derived(rows.find((r) => r.dept.id === pinnedId) || rows[0] || null);

  function rainBandText(row) {
    if (row.peakRainMmh != null) return `Máx ${row.peakRainMmh.toFixed(1)} mm/h (GFS 0.25°)`;
    return `Índice lluvia ${Math.round(row.maxRain * 100)}% (demo)`;
  }

  function windBandText(row) {
    if (row.peakGustKmh != null) return `Ráfagas hasta ${Math.round(row.peakGustKmh)} km/h (GFS 0.25°)`;
    return `Índice viento ${Math.round(row.maxWind * 100)}% (demo)`;
  }

  function hailBandText(p) {
    if (p >= 0.60) return "Alto potencial (proxy sin radar)";
    if (p >= 0.30) return "Moderado / ocasional (proxy sin radar)";
    return "Bajo (proxy sin radar)";
  }

  function stormBandText(row) {
    const capeTxt = row.peakCape != null ? ` · CAPE máx ${Math.round(row.peakCape)} J/kg` : "";
    if (row.maxStorm >= 0.70) return `Convección / descargas: alta${capeTxt}`;
    if (row.maxStorm >= 0.40) return `Convección / descargas: moderada${capeTxt}`;
    return `Actividad convectiva baja${capeTxt}`;
  }

  function impactMatrixBadge(row) {
    const prob = row.peak.val;
    const urban = row.dept.id === "ASU" || row.dept.id === "CEN" || row.dept.id === "APA" ? 1.15 : 1.0;
    const score = prob * urban;
    if (score >= 0.80) return { text: "Impacto Severo (Prob × Vulnerab.)", col: "#ef4444" };
    if (score >= 0.58) return { text: "Impacto Significativo", col: "#f97316" };
    if (score >= 0.35) return { text: "Impacto Moderado", col: "#eab308" };
    return { text: "Impacto Bajo", col: "#22c55e" };
  }
</script>

{#if open}
  <div class="bulletin-backdrop" role="dialog" aria-modal="true" aria-label="Boletín por departamento">
    <div class="bulletin-modal">
      <header class="bm-head">
        <div>
          <h2>📋 Boletín por Departamento</h2>
          <p class="bm-sub">
            Basado en el reporte de Meteorología Paraguay (DMH) ·
            Ref: {mvpData?.meta?.case_reference || "DMH-PY"} ·
            Fecha: {mvpData?.meta?.generated_utc ? `${mvpData.meta.generated_utc.slice(0, 10)} ${formatAsuncionHour(mvpData.meta.generated_utc, 0)} PY` : "En vivo"} ·
            <a href="https://www.meteorologia.gov.py/boletin-especial/" target="_blank" rel="noopener noreferrer">
              Ver oficial DMH-DINAC ↗
            </a>
          </p>
        </div>
        <button class="sheet-close" onclick={onClose} aria-label="Cerrar boletín">✕</button>
      </header>

      {#if mvpData?.meta?.data_mode === "demo_fallback"}
        <div class="al-demo-warn" role="note">
          ⚠ Datos de demostración: no usar como boletín operativo hasta que haya GFS live.
        </div>
      {/if}

      {#if pinnedRow}
        <section class="bm-pinned" style="border-left: 4px solid {severityColor(pinnedRow.peak.val)}">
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
          <div class="bm-specs">
            <div class="bm-spec-row">
              <span>🌧 <strong>Lluvias:</strong></span>
              <span class="bm-tag" style="border-color: {severityColor(pinnedRow.maxRain)}">{rainBandText(pinnedRow)}</span>
            </div>
            <div class="bm-spec-row">
              <span>💨 <strong>Vientos:</strong></span>
              <span class="bm-tag" style="border-color: {severityColor(pinnedRow.maxWind)}">{windBandText(pinnedRow)}</span>
            </div>
            <div class="bm-spec-row">
              <span>🧊 <strong>Granizo:</strong></span>
              <span class="bm-tag" style="border-color: {severityColor(pinnedRow.maxHail)}">{hailBandText(pinnedRow.maxHail)}</span>
            </div>
            <div class="bm-spec-note">⛈ {stormBandText(pinnedRow)}</div>
            <div class="bm-spec-row">
              <span>🎯 <strong>Matriz Impacto (UK Met):</strong></span>
              <span class="bm-tag" style="border-color: {impactMatrixBadge(pinnedRow).col}">
                {impactMatrixBadge(pinnedRow).text}{mvpData?.meta?.data_mode === "demo_fallback" ? " · demo" : ""}
              </span>
            </div>
          </div>
        </section>
      {/if}

      <div class="bm-tabs" role="tablist" aria-label="Filtrar matriz por fenómeno">
        <button class="bm-tab" class:active={scopeMode === "depts"} onclick={() => (scopeMode = "depts")}>18 Deptos</button>
        <button class="bm-tab" class:active={scopeMode === "districts"} onclick={() => (scopeMode = "districts")}>+48 Distritos/Barrios</button>
        {#each METRIC_TABS as t}
          <button
            class="bm-tab"
            class:active={metric === t.id}
            onclick={() => (metric = t.id)}
            role="tab"
            aria-selected={metric === t.id}
          >
            <span>{t.ico}</span><span>{t.label}</span>
          </button>
        {/each}
      </div>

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
                {#each windowIndices as idx}
                  {@const h = mvpData.meta.forecast_hours[idx]}
                  <th>
                    <button
                      class="bm-hr-btn"
                      class:active={activeHourIdx === idx}
                      onclick={() => onSelectHourIdx(idx)}
                      title="Sincronizar mapa a +{h}h"
                    >
                      <span>+{h}h</span>
                      <span class="bm-hr-py">{formatAsuncionHour(mvpData.meta.generated_utc, h)}</span>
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
                  {@const col = severityColor(c.val)}
                  {@const pct = Math.round(c.val * 100)}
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
                      <span class="bm-pct">
                        {metric === "hail_proxy" ? (pct >= 60 ? "Alto" : pct >= 30 ? "Mod" : "Bajo") : `${pct}%`}
                      </span>
                    </button>
                  </td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      {#if sources.length}
        <div class="bm-sources">
          {#each sources as s}
            <span class="bm-src-pill" class:live={s.status === "live"} class:degraded={s.status === "degraded"}>
              {s.id === "dmh_emas" ? "EMAs" : s.id === "metar" ? "METAR" : s.id === "ombg_una" ? "OMBG" : s.id === "goes19" ? "GOES-19" : "NWP"}:
              {s.status === "live" ? "vivo" : s.status === "degraded" ? "degrad." : "archivo"}
            </span>
          {/each}
        </div>
      {/if}

      <footer class="bm-foot">
        Vista experimental derivada de la grilla horaria (sin radar DMH desde mayo 2026: granizo es proxy). No reemplaza los boletines oficiales de la DMH-DINAC.
      </footer>
    </div>
  </div>
{/if}
