<script>
  import { LAYER_META, formatAsuncionDateTime } from "./geo.js";

  let {
    mvpData = null,
    layer = "rain",
    windMode = "speed",
    rainMode = "prob",
    stormMode = "prob",
    raudalMode = "risk",
    forecastHours = [],
    hourIdx = $bindable(0),
    isPlaying = false,
    dataBadge = "",
    nowcastLeads = [],
    nowcastStatus = "idle",
    minuteMode = $bindable(false),
    minuteIdx = $bindable(0),
    followNow = false,
    onManualHour = () => {},
    onSnapToNow = () => {},
    onTogglePlay = () => {},
    onOpenNowcast = () => {},
    onRequestNowcast = () => {},
  } = $props();

  let legendHelpOpen = $state(false);
  function initialCollapsed() {
    try {
      const saved = localStorage.getItem("ara_timeline_collapsed");
      if (saved !== null) return saved === "1";
    } catch { /* private mode */ }
    return typeof window !== "undefined" && window.innerWidth < 640;
  }
  let collapsed = $state(initialCollapsed());
  function toggleCollapsed() {
    collapsed = !collapsed;
    try {
      localStorage.setItem("ara_timeline_collapsed", collapsed ? "1" : "0");
    } catch { /* private mode */ }
  }

  const hasMinutes = $derived(nowcastLeads.length > 0);
  const activeMeta = $derived.by(() => {
    if (layer === "wind_gust" && windMode === "speed") return LAYER_META.wind_speed;
    if (layer === "rain" && rainMode === "rate") return LAYER_META.rain_rate;
    if (layer === "storm" && stormMode === "cape") return LAYER_META.storm_cape;
    if (layer === "flash_flood" && raudalMode === "depth") return LAYER_META.raudal_depth;
    return LAYER_META[layer];
  });
  const activeMinute = $derived(
    nowcastLeads[Math.min(minuteIdx, Math.max(0, nowcastLeads.length - 1))] ?? null
  );
  const minuteCuts = [
    { color: "#22c55e", label: "<30% Baja", meaning: "Probabilidad baja de nube fría (BT C13 ≤ −35 °C) en la celda." },
    { color: "#eab308", label: "30–54% Media", meaning: "Probabilidad media; la celda fría puede alcanzar el punto." },
    { color: "#f97316", label: "55–74% Alta", meaning: "Probabilidad alta; núcleo frío probable en el punto." },
    { color: "#ef4444", label: "≥75% Muy alta", meaning: "Probabilidad muy alta; no es una certeza ni un aviso." },
  ];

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

  function snapToNow() {
    const base = mvpData?.meta?.generated_utc;
    if (!base || !forecastHours.length) return;
    const t0 = new Date(base).getTime();
    if (Number.isNaN(t0)) return;
    const now = Date.now();
    let best = 0;
    let bestDiff = Infinity;
    forecastHours.forEach((h, i) => {
      const diff = Math.abs(t0 + h * 3600000 - now);
      if (diff < bestDiff) {
        bestDiff = diff;
        best = i;
      }
    });
    hourIdx = best;
    minuteMode = false;
    onSnapToNow();
  }

  function pyDateTime(iso) {
    if (!iso) return "—";
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return "—";
    return date.toLocaleString("es-PY", {
      day: "2-digit",
      month: "short",
      hour: "2-digit",
      minute: "2-digit",
      timeZone: "America/Asuncion",
    });
  }

  const cycleAgeHours = $derived.by(() => {
    const base = mvpData?.meta?.generated_utc;
    if (!base) return null;
    const date = new Date(base);
    if (Number.isNaN(date.getTime())) return null;
    return Math.max(0, (Date.now() - date.getTime()) / 3600000);
  });
  // GFS 0.25° cycles run every 6 h (00/06/12/18Z) and f024 is typically
  // published ~4 h later. Compare against the newest cycle that should exist
  // now instead of a fixed age, so a 00Z run at 09Z is not called stale.
  const cycleStale = $derived.by(() => {
    const base = mvpData?.meta?.generated_utc;
    if (!base) return false;
    const date = new Date(base);
    if (Number.isNaN(date.getTime())) return false;
    const sixHours = 6 * 3600000;
    const publishLatency = 4 * 3600000;
    const expected =
      Math.floor((Date.now() - publishLatency) / sixHours) * sixHours;
    return date.getTime() < expected - 30 * 60000;
  });
</script>

<footer class="timeline-dock" class:collapsed>
  <div class="dock-row">
    <button
      class="play-fab"
      onclick={onTogglePlay}
      disabled={minuteMode}
      aria-label="Reproducir animación por horas"
      title={minuteMode ? "La animación por horas está desactivada en modo minutos" : "Reproducir horas"}
    >
      {isPlaying ? "⏸" : "▶"}
    </button>
    {#if collapsed}
      <div class="timeline-compact">
        <strong>
          {minuteMode && activeMinute
            ? `+${activeMinute.lead_min} min · ${pyDateTime(activeMinute.valid_utc)} PY`
            : `+${forecastHours[hourIdx] ?? 0}h · ${formatAsuncionDateTime(mvpData?.meta?.generated_utc, forecastHours[hourIdx] ?? 0)} PY`}
        </strong>
        <span>
          {minuteMode ? "Ensamble de movimiento" : activeMeta.short}
          {#if cycleStale} · ⚠ ciclo viejo{/if}
        </span>
      </div>
    {/if}
    <div class="slider-wrap">
      <div class="slider-meta">
        <div style="display:flex;gap:4px;align-items:center;flex-wrap:wrap;">
          <button
            class="bm-tab"
            class:active={!minuteMode}
            style="padding:1px 7px;font-size:10.5px;"
            onclick={() => (minuteMode = false)}
          >
            Horas
          </button>
          <button
            class="bm-tab"
            class:active={minuteMode}
            style="padding:1px 7px;font-size:10.5px;"
            disabled={nowcastStatus === "loading" || nowcastStatus === "pending"}
            title={hasMinutes
              ? "Nowcast de movimiento 0–60 min"
              : nowcastStatus === "loading"
                ? "Cargando nowcast de corto plazo…"
                : nowcastStatus === "pending"
                  ? "Nowcast de corto plazo no disponible en este servidor"
                  : "Cargar nowcast de corto plazo"}
            onclick={() => {
              if (hasMinutes) minuteMode = true;
              else onRequestNowcast();
            }}
          >
            {nowcastStatus === "loading" ? "Cargando…" : "Minutos"}
          </button>
          {#if !minuteMode}
            <button
              class="bm-tab"
              class:following={followNow}
              style="padding:1px 7px;font-size:10.5px;"
              title={followNow
                ? "Siguiendo el paso más cercano a la hora actual"
                : "Volver al paso más cercano a la hora actual y seguirlo"}
              onclick={snapToNow}
            >
              Ahora
            </button>
          {/if}
          {#if minuteMode}
            <button
              class="bm-tab"
              style="padding:1px 7px;font-size:10.5px;"
              onclick={onOpenNowcast}
              title="Ver detalle del nowcast de corto plazo"
            >
              Detalle →
            </button>
          {/if}
        </div>
        <strong>
          {#if minuteMode && activeMinute}
            +{activeMinute.lead_min} min · {pyTime(activeMinute.valid_utc)} PY
          {:else}
            +{forecastHours[hourIdx] ?? 0}h · {formatAsuncionDateTime(mvpData?.meta?.generated_utc, forecastHours[hourIdx] ?? 0)} PY
          {/if}
        </strong>
        <span>
          {minuteMode
            ? "Ensamble de movimiento (0–60 min) · probabilidad de nube fría"
            : activeMeta.full}
        </span>
        <small class="slider-sub">
          {minuteMode
            ? "Experimental · no calibrado · 10 miembros, solo movimiento"
            : `${dataBadge} · ciclo ${formatAsuncionDateTime(mvpData?.meta?.generated_utc, 0)} PY`}
        </small>
        {#if cycleStale}
          <small class="slider-sub" style="color:#eab308;">
            ⚠ Ciclo viejo: {cycleAgeHours.toFixed(0)} h desde el ciclo.
          </small>
        {/if}
        {#if nowcastStatus === "loading"}
          <small class="slider-sub" style="color:#38bdf8;">Cargando nowcast de corto plazo…</small>
        {:else if nowcastStatus === "pending"}
          <small class="slider-sub" style="color:#f59e0b;">
            Nowcast de corto plazo no disponible en este servidor.
          </small>
        {/if}
      </div>
      <input
        type="range"
        min="0"
        max={(minuteMode ? nowcastLeads.length : forecastHours.length) - 1}
        step="1"
        value={minuteMode ? minuteIdx : hourIdx}
        oninput={(event) => {
          const value = Number(event.currentTarget.value);
          if (minuteMode) minuteIdx = value;
          else {
            onManualHour();
            hourIdx = value;
          }
        }}
        aria-label={minuteMode ? "Minutos de anticipación" : "Hora del pronóstico"}
      />
      <div class="ticks">
        {#if minuteMode}
          {#each nowcastLeads as item}
            <span>+{item.lead_min}m</span>
          {/each}
        {:else}
          {#each forecastHours as h}
            <span>+{h}h</span>
          {/each}
        {/if}
      </div>
    </div>
    <button
      class="timeline-collapse"
      type="button"
      onclick={toggleCollapsed}
      aria-expanded={!collapsed}
      aria-label={collapsed ? "Expandir línea de tiempo" : "Contraer línea de tiempo"}
      title={collapsed ? "Expandir" : "Contraer"}
    >
      {collapsed ? "▴" : "▾"}
    </button>
  </div>
  <div class="legend-strip" style="flex-wrap:wrap;gap:6px;align-items:center;">
    {#if minuteMode}
      {#each minuteCuts as cut}
        <span style="display:inline-flex;align-items:center;gap:4px;font-size:10.5px;" title={cut.meaning}>
          <i style="width:8px;height:8px;border-radius:50%;background:{cut.color};display:inline-block;"></i>
          {cut.label}
        </span>
      {/each}
      <span class="bm-sub" style="margin:0;font-size:10px;">No es una probabilidad calibrada.</span>
    {:else}
      {#each activeMeta.cuts as cut}
        <span style="display:inline-flex;align-items:center;gap:4px;font-size:10.5px;" title={cut.meaning}>
          <i style="width:8px;height:8px;border-radius:50%;background:{cut.color};display:inline-block;"></i>
          {cut.label}
        </span>
      {/each}
      <button
        type="button"
        class="bm-tab"
        style="padding:1px 6px;font-size:10px;"
        onclick={() => (legendHelpOpen = !legendHelpOpen)}
        aria-label="Explicar niveles de la leyenda"
      >
        {legendHelpOpen ? "Ocultar ?" : "¿Qué significa?"}
      </button>
    {/if}
  </div>
  {#if legendHelpOpen && !minuteMode}
    <div style="margin-top:6px;padding:8px 10px;border-radius:10px;background:rgba(15,23,42,0.94);border:1px solid var(--border);display:grid;gap:4px;font-size:11px;color:#cbd5e1;">
      <div class="legend-help-head">
        <strong style="color:#f8fafc;">{activeMeta.full}</strong>
        <button
          class="legend-help-close"
          type="button"
          onclick={() => (legendHelpOpen = false)}
          aria-label="Cerrar explicación de la leyenda"
          title="Cerrar"
        >
          ✕
        </button>
      </div>
      {#each activeMeta.cuts as cut}
        <div style="display:flex;align-items:flex-start;gap:6px;">
          <i style="width:8px;height:8px;border-radius:50%;background:{cut.color};display:inline-block;margin-top:4px;flex-shrink:0;"></i>
          <span><strong style="color:#f8fafc;">{cut.label}:</strong> {cut.meaning}</span>
        </div>
      {/each}
    </div>
  {/if}
</footer>
