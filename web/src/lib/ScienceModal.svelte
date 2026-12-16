<script>
  import { PY_DEPARTMENTS } from "./departments.js";
  import { getBestGridForPoint, sampleGridValue } from "./geo.js";
  import { STATIC_MODE } from "./mode.js";
  import DataStateNote from "./DataStateNote.svelte";

  let {
    open = false,
    mvpData = null,
    activeHour = 0,
    onClose = () => {},
  } = $props();

  let lang = $state("es"); // "es" | "gn"
  let verif = $state(null);
  let qc = $state(null);

  // P3/P4 artifacts. `*State` mirrors the fetch outcome so the UI can tell
  // "pending / not served" apart from "loaded with no data".
  //   "idle" | "ok" | "pending" | "error" | "static"
  let asos = $state(null);
  let asosState = $state("idle");
  let ens = $state(null);
  let ensState = $state("idle");
  let shadow = $state(null);
  let shadowState = $state("idle");
  let calib = $state(null);
  let calibState = $state("idle");

  let openAsos = $state(false);
  let openEns = $state(false);
  let openShadow = $state(false);
  let openCalib = $state(false);

  // Plain (non-reactive) guard: the science artifacts are fetched once per
  // modal life, not on every reactive re-run.
  let scienceLoaded = false;

  async function loadVerif() {
    if (STATIC_MODE) return;
    try {
      const res = await fetch("/api/verification");
      if (res.ok) verif = await res.json();
    } catch { /* offline */ }
  }

  async function loadQc() {
    if (STATIC_MODE) return;
    try {
      const res = await fetch("/api/nowcast/inputs");
      if (res.ok) qc = await res.json();
    } catch { /* offline */ }
  }

  /** Fetch a JSON artifact. A 404, a non-OK body or a `status: "pending"`
   *  payload all resolve to `pending`; network/parse failures to `error`. */
  async function fetchArtifact(url) {
    try {
      const res = await fetch(url, { headers: { accept: "application/json" } });
      let body = null;
      try {
        body = await res.json();
      } catch { /* empty or non-JSON body */ }
      if (res.status === 404) return { state: "pending", data: body };
      if (!res.ok) return { state: "error", data: body };
      if (body && typeof body === "object" && body.status === "pending") {
        return { state: "pending", data: body };
      }
      return { state: "ok", data: body };
    } catch {
      return { state: "error", data: null };
    }
  }

  async function loadScience() {
    if (STATIC_MODE) {
      asosState = ensState = shadowState = calibState = "static";
      return;
    }
    const [a, e, s, c] = await Promise.all([
      fetchArtifact("/api/nowcast/live-verification"),
      fetchArtifact("/api/nowcast/verification"),
      fetchArtifact("/api/nowcast/shadow-status"),
      fetchArtifact("/api/nowcast/raudal-calibration"),
    ]);
    asos = a.data;
    asosState = a.state;
    ens = e.data;
    ensState = e.state;
    shadow = s.data;
    shadowState = s.state;
    calib = c.data;
    calibState = c.state;
  }

  $effect(() => {
    if (open) {
      loadVerif();
      loadQc();
      if (!scienceLoaded) {
        scienceLoaded = true;
        loadScience();
      }
    }
  });

  /** Null-safe numeric coercion: null/undefined/empty stay missing, not 0. */
  function toNumber(v) {
    if (v === null || v === undefined || v === "") return null;
    const n = typeof v === "number" ? v : Number(v);
    return Number.isFinite(n) ? n : null;
  }

  /** Number formatting that never renders `NaN` or invents a zero. */
  function num(v, digits = 1) {
    const n = toNumber(v);
    return n === null ? "—" : n.toFixed(digits);
  }

  function int(v) {
    const n = toNumber(v);
    return n === null ? "—" : String(Math.round(n));
  }

  /** Fraction (0..1) -> percentage text. */
  function pct(v, digits = 0) {
    const n = toNumber(v);
    return n === null ? "—" : `${(n * 100).toFixed(digits)}%`;
  }

  function kmh(v, digits = 1) {
    const n = toNumber(v);
    return n === null ? "—" : `${n.toFixed(digits)} km/h`;
  }

  /** ISO timestamp -> "HH:MMZ" (or "—"). */
  function shortTime(ts) {
    if (typeof ts !== "string" || ts.length < 16) return "—";
    const m = ts.match(/T(\d{2}:\d{2})/);
    return m ? `${m[1]}Z` : "—";
  }

  /** ISO timestamp -> "YYYY-MM-DD HH:MMZ" (or "—"). */
  function shortDate(ts) {
    if (typeof ts !== "string" || ts.length < 16) return "—";
    return `${ts.slice(0, 10)} ${shortTime(ts)}`;
  }

  function availability(state) {
    if (state === "error") {
      return "No se pudo leer el artefacto (error de red).";
    }
    if (state === "ok") {
      // Loaded a body without the expected payload shape.
      return "El artefacto llegó vacío.";
    }
    return "El servidor todavía no publica este artefacto.";
  }

  const asosRows = $derived.by(() => {
    const tw = asos?.truth_window;
    if (!tw || typeof tw !== "object") return [];
    return Object.entries(tw)
      .map(([id, w]) => ({
        id,
        n_reports: w?.n_reports ?? null,
        n_gust_reports: w?.n_gust_reports ?? null,
        max_gust_kmh: w?.max_gust_kmh ?? null,
        max_gust_utc: w?.max_gust_utc ?? null,
      }))
      .sort((a, b) => {
        const ga = Number.isFinite(a.max_gust_kmh) ? a.max_gust_kmh : -1;
        const gb = Number.isFinite(b.max_gust_kmh) ? b.max_gust_kmh : -1;
        return gb - ga;
      });
  });

  const rankBars = $derived.by(() => {
    const freq =
      ens?.summary?.rank_histogram?.frequency ??
      ens?.rank_histogram?.frequency ??
      [];
    if (!Array.isArray(freq) || !freq.length) return [];
    const clean = freq
      .map((f) => (typeof f === "number" && Number.isFinite(f) ? f : 0))
      .map((f) => Math.max(0, f));
    const max = Math.max(...clean, 0);
    if (!(max > 0)) return clean.map(() => 4);
    return clean.map((f) => Math.max(4, (f / max) * 100));
  });

  const shadowGate = $derived.by(() => {
    if (!shadow) return null;
    const coverage = Number(shadow.coverage);
    const nonLive = Number(shadow.non_live_fraction);
    if (!Number.isFinite(coverage) || !Number.isFinite(nonLive)) return null;
    return coverage >= 0.9 && nonLive <= 0.1;
  });

  const shadowGapCount = $derived(
    Array.isArray(shadow?.gaps) ? shadow.gaps.length : null,
  );

  const qcStatus = $derived(qc?.data_quality?.status ?? qc?.status ?? "unavailable");
  const qcMask = $derived(qc?.data_quality?.sensor_mask ?? qc?.sensor_mask ?? {});
  const qcEnabled = $derived(Object.values(qcMask).filter(Boolean).length);
  const qcTotal = $derived(Object.keys(qcMask).length);
  const qcFlags = $derived(qc?.data_quality?.quality_flags ?? qc?.quality_flags ?? []);

  const fast3gSummary = $derived.by(() => {
    if (!mvpData?.meta) return [];
    const hours = mvpData.meta.forecast_hours || [];
    const candidates = [activeHour, ...hours].filter((h, i, arr) => arr.indexOf(h) === i);
    const rows = [];
    for (const d of PY_DEPARTMENTS) {
      let picked = null;
      for (const h of candidates) {
        const r = getBestGridForPoint(mvpData, h, d.lon, d.lat);
        if (r.frame && r.grid) {
          picked = { grid: r.grid, frame: r.frame, hour: h };
          break;
        }
      }
      if (!picked) continue;
      const { grid, frame, hour } = picked;
      const rain = Math.round(sampleGridValue(frame.rain, grid, d.lon, d.lat) * 100);
      const wind = Math.round(sampleGridValue(frame.wind_gust, grid, d.lon, d.lat) * 100);
      rows.push({ name: d.name, rain, wind, hour });
    }
    return rows.sort((a, b) => Math.max(b.rain, b.wind) - Math.max(a.rain, a.wind));
  });
</script>

{#if open}
  <div class="bulletin-backdrop" role="dialog" aria-modal="true" aria-label="Verificación científica y modo 3G">
    <div class="bulletin-modal">
      <header class="bm-head">
        <div>
          <h2>📊 {lang === "gn" ? "Techaukaha ha Verificación" : "Verificación, 3G & Guaraní"}</h2>
          <p class="bm-sub">
            {lang === "gn"
              ? "Marandu ñepyrũ — Ndaha'éi DMH-DINAC oficial (en revisión nativa)"
              : "Transparencia científica · Shadow Mode (VERIFICATION_PROTOCOL.md)"}
          </p>
        </div>
        <button class="sheet-close" onclick={onClose} aria-label="Cerrar verificación">✕</button>
      </header>

      <div class="bm-tabs">
        <button class="bm-tab" class:active={lang === "es"} onclick={() => (lang = "es")}>🇪🇸 Español</button>
        <button class="bm-tab" class:active={lang === "gn"} onclick={() => (lang = "gn")}>🇵🇾 Guaraní (piloto)</button>
      </div>

      {#if STATIC_MODE}
        <DataStateNote
          kind="static"
          title="Modo demo estático"
          detail="La verificación en vivo, el ensamble de corto plazo y la temporada en sombra requieren el servidor API."
        />
      {:else if mvpData?.meta?.data_mode === "demo_fallback"}
        <DataStateNote
          kind="demo"
          title="Datos de demostración"
          detail="Los valores del modo 3G no son operativos hasta que haya GFS live."
        />
      {/if}

      {#if !STATIC_MODE && qc}
        <div class="bm-specs" style="margin-top:0.4rem">
          <div class="bm-spec-row">
            <span>QC del nowcast:</span>
            <span
              class="bm-tag"
              style={`border-color:${qcStatus === "ok" ? "#22c55e" : qcStatus === "degraded" ? "#eab308" : "#ef4444"}`}
            >{qcStatus}</span>
          </div>
          <div class="bm-spec-row">
            <span>Sensores usables:</span>
            <span class="bm-tag" style="border-color:var(--accent)">{qcEnabled}/{qcTotal}</span>
          </div>
          {#if qcFlags.length}
            <div class="bm-spec-row">
              <span>Flags:</span>
              <span class="bm-sub" style="margin:0">{qcFlags.slice(0, 4).join(" · ")}</span>
            </div>
          {/if}
        </div>
      {:else if !STATIC_MODE}
        <p class="bm-sub" style="margin:0.2rem 0;">QC del nowcast no disponible todavía.</p>
      {/if}

      {#if verif}
        <div class="verif-grid">
          <div class="hm-cell"><span class="hm-k">Estaciones vivas</span><span class="hm-v" style="color:var(--accent)">{verif.live_stations_count}</span></div>
          <div class="hm-cell"><span class="hm-k">Tormentas TSRA</span><span class="hm-v" style="color:#b83232">{verif.live_storm_reports}</span></div>
          <div class="hm-cell"><span class="hm-k">Reportes ciudadanos</span><span class="hm-v" style="color:#d4a03c">{verif.citizen_reports_count}</span></div>
          <div class="hm-cell"><span class="hm-k">Controles sin raudal</span><span class="hm-v" style="color:#528a6b">{verif.negative_controls_count ?? 0} / 30</span></div>
        </div>
        <div class="bm-specs">
          <div class="bm-spec-row">
            <span>Meta POD / FAR:</span>
            <span class="bm-tag" style="border-color:var(--accent)">POD ≥ 0.60 · FAR ≤ 0.40</span>
          </div>
          <div class="bm-spec-row">
            <span>Horizonte estratificado:</span>
            <span class="bm-tag" style="border-color:#eab308">MCS 60m · Wake Low 45m · Celda 30m</span>
          </div>
          {#if verif.shadow_metrics}
            <div class="bm-spec-row">
              <span>Contador sombra en vivo:</span>
              <span class="bm-tag" style="border-color:#64748b">
                n = {verif.shadow_metrics.sample_size ?? "—"}
                {verif.shadow_metrics.descriptive_only ? "· muestra insuficiente (sin skill)" : "· provisional"}
              </span>
            </div>
          {/if}
        </div>
      {/if}

      <!-- P3: ASOS station verification (descriptive only) -->
      <button
        type="button"
        class="bm-tab"
        style="width:100%;justify-content:space-between;border-radius:8px;margin-top:8px"
        aria-expanded={openAsos}
        aria-controls="science-asos"
        onclick={() => (openAsos = !openAsos)}
      >
        <span>🛰 Verificación con estaciones (ASOS)</span>
        <span aria-hidden="true">{openAsos ? "▾" : "▸"}</span>
      </button>
      {#if openAsos}
        <section id="science-asos" style="margin-top:6px">
          {#if asosState === "ok" && asos}
            <div class="verif-grid" style="grid-template-columns:repeat(3,1fr)">
              <div class="hm-cell">
                <span class="hm-k">Estado</span>
                <span class="hm-v" style="color:var(--accent);font-size:11px">{asos.status ?? "—"}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Ciclo</span>
                <span class="hm-v" style="font-size:10px">{shortDate(asos.cycle_utc)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Filas</span>
                <span class="hm-v">{int(asos.n_rows)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Positivos ≥ {num(asos.threshold_kmh, 0)} km/h</span>
                <span class="hm-v" style="color:#ef4444">{int(asos.n_positive)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Ráfaga máx. obs.</span>
                <span class="hm-v" style="color:#eab308;font-size:11px">{kmh(asos.observed_max_gust_kmh)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Negativos</span>
                <span class="hm-v" style="color:#22c55e">{int(asos.n_negative)}</span>
              </div>
            </div>

            <div class="bm-specs" style="margin-top:6px">
              <div class="bm-spec-row">
                <span>Alcance:</span>
                <span class="bm-tag" style="border-color:var(--accent)">Descriptivo · sin claim de skill</span>
              </div>
              <div class="bm-spec-row">
                <span>Modo de datos:</span>
                <span class="bm-tag" style="border-color:#64748b">{asos.data_mode ?? "—"}</span>
              </div>
            </div>

            {#if asosRows.length}
              <table style="width:100%;border-collapse:collapse;font-size:10.5px;margin-top:6px">
                <thead>
                  <tr style="color:var(--muted);text-align:left">
                    <th style="font-weight:600;padding:2px 4px">Estación</th>
                    <th style="font-weight:600;padding:2px 4px">Rep.</th>
                    <th style="font-weight:600;padding:2px 4px">Ráfaga</th>
                    <th style="font-weight:600;padding:2px 4px">Hora</th>
                  </tr>
                </thead>
                <tbody>
                  {#each asosRows as row (row.id)}
                    <tr style="border-top:1px solid var(--border)">
                      <td style="padding:2px 4px">{row.id}</td>
                      <td style="padding:2px 4px">{int(row.n_reports)}</td>
                      <td style="padding:2px 4px">{kmh(row.max_gust_kmh, 0)}</td>
                      <td style="padding:2px 4px">{shortTime(row.max_gust_utc)}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else}
              <p class="al-impact-note" style="margin:6px 0 0">Sin ventana de verdad por estación en este ciclo.</p>
            {/if}
            <p class="al-impact-note" style="margin:4px 0 0">
              Verdad: {asos.truth_source ?? "ASOS"} · índice 0–100 no calibrado.
            </p>
          {:else if !STATIC_MODE}
            <DataStateNote
              kind="pending"
              title="Verificación con estaciones pendiente"
              detail={availability(asosState)}
            />
          {/if}
        </section>
      {/if}

      <!-- P4a: short-range ensemble verification -->
      <button
        type="button"
        class="bm-tab"
        style="width:100%;justify-content:space-between;border-radius:8px;margin-top:6px"
        aria-expanded={openEns}
        aria-controls="science-ens"
        onclick={() => (openEns = !openEns)}
      >
        <span>🌀 Ensamble de corto plazo (0–60 min)</span>
        <span aria-hidden="true">{openEns ? "▾" : "▸"}</span>
      </button>
      {#if openEns}
        <section id="science-ens" style="margin-top:6px">
          {#if ensState === "ok" && ens}
            <div class="verif-grid" style="grid-template-columns:repeat(3,1fr)">
              <div class="hm-cell">
                <span class="hm-k">Casos</span>
                <span class="hm-v">{int(ens.n_cases)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">CRPS medio</span>
                <span class="hm-v" style="color:var(--accent)">{num(ens.summary?.mean_crps, 2)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Brier medio</span>
                <span class="hm-v" style="color:#22c55e">{num(ens.summary?.mean_brier, 3)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">RMSE (°C)</span>
                <span class="hm-v" style="color:#eab308">{num(ens.summary?.mean_rmse, 2)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Spread medio (°C)</span>
                <span class="hm-v">{num(ens.summary?.mean_spread_c, 2)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Inflación spread</span>
                <span class="hm-v">{num(ens.spread_inflation, 1)}×</span>
              </div>
            </div>

            <div class="bm-specs" style="margin-top:6px">
              <div class="bm-spec-row">
                <span>Claim de skill:</span>
                <span class="bm-tag" style="border-color:#ef4444">
                  is_skill_claim = {String(ens.is_skill_claim ?? false)}
                </span>
              </div>
              <div class="bm-spec-row">
                <span>Miembros / umbral:</span>
                <span class="bm-tag" style="border-color:#64748b">
                  {int(ens.members)} miembros · {num(ens.threshold_c, 0)} °C
                </span>
              </div>
            </div>

            <div style="margin-top:6px">
              <span class="hm-k" style="font-size:9px">Histograma de rangos (frecuencia)</span>
              <div
                style="display:flex;align-items:flex-end;gap:2px;height:38px;margin-top:3px"
                role="img"
                aria-label="Histograma de rangos del ensamble"
              >
                {#each rankBars as h, i}
                  <div
                    title={`bin ${i}: ${num(ens.summary?.rank_histogram?.frequency?.[i] ?? ens.rank_histogram?.frequency?.[i], 3)}`}
                    style={`flex:1;height:${h.toFixed(1)}%;min-height:2px;background:var(--accent);border-radius:2px 2px 0 0;opacity:0.85`}
                  ></div>
                {/each}
              </div>
              {#if rankBars.length}
                <p class="al-impact-note" style="margin:2px 0 0">
                  Frecuencia por bin de rango (0 = miembro más frío).
                </p>
              {:else}
                <p class="al-impact-note" style="margin:2px 0 0">Histograma no disponible.</p>
              {/if}
            </div>

            <p class="al-impact-note" style="margin:4px 0 0">
              No calibrado; muestra pequeña. {ens.limitations?.[0] ?? ""}
            </p>
          {:else if !STATIC_MODE}
            <DataStateNote
              kind="pending"
              title="Ensamble de corto plazo pendiente"
              detail={availability(ensState)}
            />
          {/if}
        </section>
      {/if}

      <!-- P4b: shadow-season coverage gate -->
      <button
        type="button"
        class="bm-tab"
        style="width:100%;justify-content:space-between;border-radius:8px;margin-top:6px"
        aria-expanded={openShadow}
        aria-controls="science-shadow"
        onclick={() => (openShadow = !openShadow)}
      >
        <span>🌓 Temporada en sombra</span>
        <span aria-hidden="true">{openShadow ? "▾" : "▸"}</span>
      </button>
      {#if openShadow}
        <section id="science-shadow" style="margin-top:6px">
          {#if shadowState === "ok" && shadow}
            <div class="verif-grid" style="grid-template-columns:repeat(2,1fr)">
              <div class="hm-cell">
                <span class="hm-k">Snapshots</span>
                <span class="hm-v">{int(shadow.n_snapshots)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Cobertura</span>
                <span class="hm-v" style="color:var(--accent)">{pct(shadow.coverage, 1)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">No-live</span>
                <span class="hm-v" style="color:#ef4444">{pct(shadow.non_live_fraction, 1)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Extensión</span>
                <span class="hm-v">{num(shadow.span_days, 1)} d</span>
              </div>
            </div>

            <div class="bm-specs" style="margin-top:6px">
              <div class="bm-spec-row">
                <span>Compuerta (cov ≥ 90% · no-live ≤ 10%):</span>
                {#if shadowGate === null}
                  <span class="bm-tag" style="border-color:#64748b">—</span>
                {:else}
                  <span
                    class="bm-tag"
                    style={`border-color:${shadowGate ? "#22c55e" : "#ef4444"};color:${shadowGate ? "#22c55e" : "#ef4444"}`}
                  >{shadowGate ? "CUMPLIDA" : "NO CUMPLIDA"}</span>
                {/if}
              </div>
              <div class="bm-spec-row">
                <span>Brechas / frames PY faltantes:</span>
                <span class="bm-tag" style="border-color:#eab308">
                  {shadowGapCount === null ? "—" : shadowGapCount} · {int(shadow.missing_py_frames)}
                </span>
              </div>
              <div class="bm-spec-row">
                <span>Fracción demo:</span>
                <span class="bm-tag" style="border-color:#64748b">{pct(shadow.demo_fraction, 1)}</span>
              </div>
            </div>

            <p class="al-impact-note" style="margin:4px 0 0">
              La temporada sigue abierta. Generado: {shortDate(shadow.generated_utc)}.
            </p>
          {:else if !STATIC_MODE}
            <DataStateNote
              kind="pending"
              title="Temporada en sombra pendiente"
              detail={availability(shadowState)}
            />
          {/if}
        </section>
      {/if}

      <!-- Calibration readiness (raudal truth) -->
      <button
        type="button"
        class="bm-tab"
        style="width:100%;justify-content:space-between;border-radius:8px;margin-top:6px"
        aria-expanded={openCalib}
        aria-controls="science-calibration"
        onclick={() => (openCalib = !openCalib)}
      >
        <span>🧪 Calibración y verdad</span>
        <span aria-hidden="true">{openCalib ? "▾" : "▸"}</span>
      </button>
      {#if openCalib}
        <section id="science-calibration" style="margin-top:6px">
          {#if calibState === "ok" && calib}
            <div class="verif-grid" style="grid-template-columns:repeat(2,1fr)">
              <div class="hm-cell">
                <span class="hm-k">Eventos reales</span>
                <span class="hm-v">{int(calib.n_events)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Cruces SEN</span>
                <span class="hm-v">{int(calib.n_matched_events)}/{int(calib.n_crosswalk)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Segmentos positivos</span>
                <span class="hm-v">{int(calib.n_positive_segments)}</span>
              </div>
              <div class="hm-cell">
                <span class="hm-k">Controles negativos</span>
                <span class="hm-v">{int(calib.n_negative_controls)}</span>
              </div>
            </div>
            <div class="bm-specs" style="margin-top:6px">
              <div class="bm-spec-row">
                <span>Estado de calibración:</span>
                <span
                  class="bm-tag"
                  style={`border-color:${calib.calibration_ready ? "#22c55e" : "#eab308"};color:${calib.calibration_ready ? "#22c55e" : "#eab308"}`}
                >
                  {calib.status === "ready" ? "LISTA" : "NO LISTA"}
                </span>
              </div>
              <div class="bm-spec-row">
                <span>Criterio:</span>
                <span class="bm-sub" style="margin:0">
                  ≥{int(calib.criteria?.min_events)} eventos · ≥{int(calib.criteria?.min_negative_controls)} controles
                </span>
              </div>
            </div>
            <p class="al-impact-note" style="margin:4px 0 0">
              {calib.caveat || "Sin calibración formal; no es un aviso."}
            </p>
          {:else}
            <DataStateNote
              kind="pending"
              title="Calibración de raudal pendiente"
              detail={availability(calibState)}
            />
          {/if}
        </section>
      {/if}

      <section class="fast-3g">
        <div class="al-prev-tag">
          {lang === "gn"
            ? `Modo 3G (Guaraní piloto) — +${activeHour}h`
            : `Modo Texto Rápido (3G / Baja señal) — +${activeHour}h`}
        </div>
        {#if fast3gSummary.length === 0}
          <p class="bm-sub" style="margin:0;">Cargando resumen o sin frame disponible para este paso.</p>
        {/if}
        {#each fast3gSummary as row}
          <div class="fast-3g-row">
            <strong>{row.name}</strong>
            <span>
              {lang === "gn"
                ? `Ama ≥15 ${row.rain}% · Yvytu ≥70 ${row.wind}%`
                : `Lluvia ≥15 mm/h ${row.rain}% · Ráfaga ≥70 km/h ${row.wind}%`}
            </span>
          </div>
        {/each}
      </section>

      <footer class="bm-foot">
        {lang === "gn"
          ? "Ko tembiporu oĩ jeykuaápe (shadow mode). Ehendu meme DMH-DINAC marandu tee."
          : "Sin radar DMH desde mayo 2026: el granizo es proxy experimental. Consultá siempre DMH-DINAC."}
      </footer>
    </div>
  </div>
{/if}
