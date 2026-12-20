<script>
  import {
    LAYER_META,
    asuncionDateKey,
    effectiveForecastBaseUtc,
    formatAsuncionCalendarDay,
    formatAsuncionTime,
    isForecastExpired,
  } from "./geo.js";
  import Icon from "./Icon.svelte";

  let {
    mvpData = null,
    layer = "rain",
    windMode = $bindable("speed"),
    rainMode = $bindable("rate"),
    stormMode = $bindable("cape"),
    raudalMode = $bindable("risk"),
    forecastHours = [],
    hourIdx = $bindable(0),
    isPlaying = false,
    layersOpen = false,
    sheetOpen = false,
    severitySeries = [],
    dataBadge = "",
    nowcastLeads = [],
    nowcastStatus = "idle",
    minuteMode = $bindable(false),
    minuteIdx = $bindable(0),
    followNow = false,
    nowTick = 0,
    dataStatus = { live: false, label: "datos", age: "" },
    onOpenStatus = () => {},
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
    return typeof window !== "undefined" && (window.innerWidth < 1100 || window.innerHeight < 900);
  }
  let collapsed = $state(initialCollapsed());
  let wheelAccum = 0;
  function handleTimelineWheel(event) {
    const total = minuteMode ? nowcastLeads.length : forecastHours.length;
    if (total <= 1) return;
    const rawDelta =
      Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (!rawDelta) return;
    event.preventDefault();
    event.stopPropagation();
    wheelAccum += rawDelta;
    const threshold = 24;
    if (Math.abs(wheelAccum) < threshold) return;
    const step = wheelAccum > 0 ? 1 : -1;
    wheelAccum = 0;
    if (minuteMode) {
      const next = Math.max(0, Math.min(total - 1, minuteIdx + step));
      if (next !== minuteIdx) minuteIdx = next;
    } else {
      const next = Math.max(0, Math.min(total - 1, hourIdx + step));
      if (next !== hourIdx) {
        onManualHour();
        hourIdx = next;
      }
    }
  }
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

  const FRIENDLY_LAYER = {
    threat: "Resumen",
    rain: "Lluvia",
    storm: "Tormentas",
    wind_gust: "Viento",
    hail_proxy: "Granizo",
    flash_flood: "Raudal",
  };
  const friendlyLayerName = $derived(
    minuteMode ? "Corto plazo (0–60m)" : (FRIENDLY_LAYER[layer] || activeMeta?.short || "Clima")
  );
  const baseUtc = $derived(effectiveForecastBaseUtc(mvpData?.meta, nowTick || Date.now()));
  const forecastExpired = $derived(isForecastExpired(mvpData?.meta, forecastHours, nowTick || Date.now()));
  const dayChangeIdx = $derived.by(() => {
    const t0 = Date.parse(baseUtc);
    if (Number.isNaN(t0) || forecastHours.length < 2) return -1;
    const prev0 = asuncionDateKey(new Date(t0 + forecastHours[0] * 3600000));
    let prevKey = prev0;
    for (let i = 1; i < forecastHours.length; i += 1) {
      const k = asuncionDateKey(new Date(t0 + forecastHours[i] * 3600000));
      if (k && prevKey && k !== prevKey) return i;
      prevKey = k;
    }
    return -1;
  });

  function snapToNow() {
    const base = baseUtc;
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
    void nowTick;
    const base = mvpData?.meta?.generated_utc;
    if (!base) return null;
    const date = new Date(base);
    if (Number.isNaN(date.getTime())) return null;
    return Math.max(0, ((nowTick || Date.now()) - date.getTime()) / 3600000);
  });
  // Position of "now" between the discrete leads, in slider index space.
  const nowPos = $derived.by(() => {
    const base = baseUtc;
    if (!base || forecastHours.length < 2) return null;
    const t0 = new Date(base).getTime();
    if (Number.isNaN(t0)) return null;
    const nowLead = ((nowTick || Date.now()) - t0) / 3600000;
    if (
      nowLead < forecastHours[0] ||
      nowLead > forecastHours[forecastHours.length - 1]
    ) {
      return null;
    }
    for (let i = 0; i < forecastHours.length - 1; i += 1) {
      const a = forecastHours[i];
      const b = forecastHours[i + 1];
      if (nowLead >= a && nowLead <= b) {
        const frac = b === a ? 0 : (nowLead - a) / (b - a);
        return ((i + frac) / (forecastHours.length - 1)) * 100;
      }
    }
    return null;
  });
  // GFS 0.25° cycles run every 6 h (00/06/12/18Z) and f024 is typically
  // published ~4 h later. Compare against the newest cycle that should exist
  // now instead of a fixed age, so a 00Z run at 09Z is not called stale.
  const cycleStale = $derived.by(() => {
    void nowTick;
    const base = mvpData?.meta?.generated_utc;
    if (!base) return false;
    const date = new Date(base);
    if (Number.isNaN(date.getTime())) return false;
    const sixHours = 6 * 3600000;
    const publishLatency = 4 * 3600000;
    const expected =
      Math.floor(((nowTick || Date.now()) - publishLatency) / sixHours) * sixHours;
    return date.getTime() < expected - 30 * 60000;
  });
  const SCALE_TICKS = {
    threat: ["Bajo", "Moderado", "Alto", "Muy alto"],
    rain_rate: ["0", "2", "10", "25+", "mm/h"],
    rain: ["<30%", "30–54%", "55–74%", "≥75%"],
    wind_speed: ["0", "20", "40", "60", "80+ km/h"],
    wind_gust: ["<30%", "30–54%", "55–74%", "≥75%"],
    storm_cape: ["<500", "1500", "3000", "4500+ J/kg"],
    storm: ["<30%", "30–54%", "55–74%", "≥75%"],
    hail_proxy: ["<30%", "30–54%", "55–74%", "≥75%"],
    flash_flood: ["<30%", "30–54%", "55–74%", "≥75%"],
    raudal_depth: ["0", "0.1", "0.3", "0.5", "1.0+ m"],
  };

  const activeScaleKey = $derived.by(() => {
    if (minuteMode) return "storm";
    if (layer === "wind_gust" && windMode === "speed") return "wind_speed";
    if (layer === "rain" && rainMode === "rate") return "rain_rate";
    if (layer === "storm" && stormMode === "cape") return "storm_cape";
    if (layer === "flash_flood" && raudalMode === "depth") return "raudal_depth";
    return layer;
  });

  const activeScaleTicks = $derived(
    SCALE_TICKS[activeScaleKey] || ["Bajo", "Moderado", "Alto", "Muy alto"]
  );

  const activeLegendTitle = $derived(
    minuteMode ? "Corto plazo (0–60m) — probabilidad de núcleo frío (GOES-19)" : activeMeta.full
  );

  const activeLegendCuts = $derived(minuteMode ? minuteCuts : activeMeta.cuts);

  const showTickLabel = (idx) => {
    if (forecastHours.length <= 12) return true;
    if (idx === 0 || idx === dayChangeIdx) return true;
    if (idx === forecastHours.length - 1) {
      return Math.abs(idx - dayChangeIdx) >= 2 && idx % 3 !== 1;
    }
    if (dayChangeIdx >= 0 && Math.abs(idx - dayChangeIdx) === 1) return false;
    return idx % 3 === 0;
  };

  const tickLabelText = (h, idx) => {
    if (!showTickLabel(idx)) return "·";
    if (idx === 0 && nowPos != null && nowPos < 10) return "Ahora";
    const hh = formatAsuncionTime(baseUtc, h).slice(0, 2);
    if (idx === dayChangeIdx) {
      const dayLabel = formatAsuncionCalendarDay(baseUtc, h, nowTick || Date.now());
      const shortDay = dayLabel.startsWith("Hoy")
        ? "Hoy"
        : dayLabel.startsWith("Mañana")
          ? "Mañ"
          : dayLabel.startsWith("Ayer")
            ? "Ayer"
            : dayLabel.split(" ")[0];
      return `${shortDay}·${hh}h`;
    }
    return `${hh}h`;
  };
  // Tick labels/tooltips only change with the NWP cycle, not with the slider
  // hour. Compute them once instead of re-formatting 20+ Intl dates per input.
  const tickItems = $derived.by(() => {
    if (!baseUtc || !forecastHours.length) return [];
    const now = nowTick || Date.now();
    return forecastHours.map((h, idx) => ({
      h,
      idx,
      label: tickLabelText(h, idx),
      title: `${formatAsuncionCalendarDay(baseUtc, h, now)} · ${formatAsuncionTime(baseUtc, h)} PY`,
      isDay: idx === dayChangeIdx,
      hidden: !showTickLabel(idx),
    }));
  });
  const selectedHourCore = $derived.by(() => {
    if (minuteMode && activeMinute) return pyDateTime(activeMinute.valid_utc);
    if (!baseUtc) return "—";
    return `${formatAsuncionCalendarDay(baseUtc, forecastHours[hourIdx] ?? 0, nowTick || Date.now())} · ${formatAsuncionTime(baseUtc, forecastHours[hourIdx] ?? 0)}`;
  });
</script>

<footer class="timeline-dock" class:collapsed class:sheet-open={sheetOpen}>
  <div class="dock-row" onwheel={handleTimelineWheel}>
    <button
      class="play-fab"
      onclick={onTogglePlay}
      aria-label={minuteMode ? "Reproducir nowcast 0–60 min" : "Reproducir animación por horas"}
      title={minuteMode ? "Reproducir nowcast 0–60 min" : "Reproducir horas"}
    >
      <Icon name={isPlaying ? "pause" : "play"} size={14} />
    </button>
    {#if collapsed}
      <div class="timeline-compact">
        <strong>
          {minuteMode && activeMinute ? `${selectedHourCore} PY` : selectedHourCore}
        </strong>
        <span>{friendlyLayerName}</span>
      </div>
    {/if}
    <div class="slider-wrap">
      <div class="slider-meta">
        <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;width:100%;flex-wrap:wrap;">
          <button
            type="button"
            onclick={snapToNow}
            title="Tocar para volver a la hora actual"
            style="background:transparent;border:0;padding:0;color:#f8fafc;font-size:13.5px;font-weight:700;cursor:pointer;display:flex;align-items:center;gap:6px;"
          >
            <span>{selectedHourCore}</span>
            <span style="font-weight:500;color:#94a3b8;font-size:12px;">· {friendlyLayerName}{!minuteMode && !selectedHourCore.startsWith("Ayer") ? " · próxima hora" : ""}</span>
          </button>
          <div style="display:flex;gap:4px;align-items:center;flex-wrap:wrap;">
            {#if hasMinutes || nowcastStatus === "loading"}
              <button
                class="bm-tab"
                class:active={!minuteMode}
                style="padding:2px 7px;font-size:10.5px;"
                onclick={() => (minuteMode = false)}
              >
                24h
              </button>
              <button
                class="bm-tab"
                class:active={minuteMode}
                style="padding:2px 7px;font-size:10.5px;"
                disabled={nowcastStatus === "loading"}
                onclick={() => {
                  if (hasMinutes) minuteMode = true;
                  else onRequestNowcast();
                }}
              >
                {nowcastStatus === "loading" ? "…" : "En vivo 0–60m"}
              </button>
            {/if}
            {#if !minuteMode}
              {#if layer === "rain"}
                <div class="bm-tabs" style="gap:2px;">
                  <button class="bm-tab" class:active={rainMode === "rate"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (rainMode = "rate")}>mm/h</button>
                  <button class="bm-tab" class:active={rainMode === "prob"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (rainMode = "prob")}>%</button>
                </div>
              {:else if layer === "storm"}
                <div class="bm-tabs" style="gap:2px;">
                  <button class="bm-tab" class:active={stormMode === "cape"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (stormMode = "cape")}>CAPE</button>
                  <button class="bm-tab" class:active={stormMode === "prob"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (stormMode = "prob")}>%</button>
                </div>
              {:else if layer === "wind_gust"}
                <div class="bm-tabs" style="gap:2px;">
                  <button class="bm-tab" class:active={windMode === "speed"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (windMode = "speed")}>km/h</button>
                  <button class="bm-tab" class:active={windMode !== "speed"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (windMode = "prob")}>%</button>
                </div>
              {:else if layer === "flash_flood"}
                <div class="bm-tabs" style="gap:2px;">
                  <button class="bm-tab" class:active={raudalMode === "risk"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (raudalMode = "risk")}>Riesgo</button>
                  <button class="bm-tab" class:active={raudalMode === "depth"} style="padding:2px 6px;font-size:10px;" type="button" onclick={() => (raudalMode = "depth")}>Prof.</button>
                </div>
              {/if}
            {/if}
          </div>
        </div>
      </div>
      <div class="slider-track">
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
        {#if !minuteMode && nowPos != null}
          <span class="now-marker" style={`left:${nowPos}%`} title="Hora actual" aria-hidden="true"></span>
        {/if}
      </div>
      <div class="ticks">
        {#if minuteMode}
          {#each nowcastLeads as item}
            <span>+{item.lead_min}m</span>
          {/each}
        {:else}
          {#each tickItems as item}
            <span
              title={item.title}
              style={item.isDay
                ? "color:var(--accent);font-weight:700;"
                : item.hidden
                  ? "opacity:0.35;"
                  : undefined}
            >
              {item.label}
            </span>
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
  {#if !layersOpen || minuteMode}
  <button
    type="button"
    class="legend-strip"
    onclick={() => (legendHelpOpen = !legendHelpOpen)}
    style="width:100%;background:transparent;border:0;padding:5px 0 0;cursor:pointer;display:flex;flex-direction:column;gap:4px;color:#cbd5e1;font-size:10.5px;"
    aria-expanded={legendHelpOpen}
    title="Tocar para ver qué significa cada color"
  >
    <span style="display:flex;align-items:center;gap:8px;width:100%;">
      <span style={`flex:1;height:4px;border-radius:999px;background:linear-gradient(90deg,${activeLegendCuts.map((c) => c.color).join(", ")});`}></span>
      <span style="padding:1px 7px;border-radius:999px;border:1px solid var(--border-strong);background:var(--surface-elevated);color:var(--text);font-size:10px;font-weight:600;white-space:nowrap;">Escala</span>
    </span>
    <span style="display:flex;justify-content:space-between;width:calc(100% - 62px);font-size:10px;color:#94a3b8;font-variant-numeric:tabular-nums;">
      {#each activeScaleTicks as tick}
        <span>{tick}</span>
      {/each}
    </span>
  </button>
  {/if}
  {#if legendHelpOpen && (!layersOpen || minuteMode)}
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Explicación de la escala"
      tabindex="-1"
      style="position:fixed;inset:0;z-index:40;background:rgba(2,6,23,0.62);backdrop-filter:blur(3px);display:flex;align-items:flex-end;justify-content:center;padding:16px;"
      onclick={(e) => { if (e.target === e.currentTarget) legendHelpOpen = false; }}
      onkeydown={(e) => { if (e.key === "Escape") legendHelpOpen = false; }}
    >
      <div style="width:min(440px,100%);margin-bottom:84px;padding:14px 16px;border-radius:14px;background:#0f172a;border:1px solid rgba(56,189,248,0.35);box-shadow:0 20px 50px rgba(0,0,0,0.6);display:grid;gap:10px;font-size:12.5px;color:#cbd5e1;">
        <div class="legend-help-head" style="display:flex;align-items:flex-start;justify-content:space-between;gap:10px;">
          <div>
            <div style="font-size:11px;text-transform:uppercase;letter-spacing:0.06em;color:var(--accent);font-weight:700;">¿Cómo leer esta escala?</div>
            <strong style="color:#f8fafc;font-size:14px;">{activeLegendTitle}</strong>
          </div>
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
        <div style="display:grid;gap:8px;">
          {#each activeLegendCuts as cut}
            <div style="display:flex;align-items:flex-start;gap:9px;padding:7px 9px;border-radius:9px;background:rgba(30,41,59,0.65);border:1px solid rgba(148,163,184,0.14);">
              <i style="width:11px;height:11px;border-radius:50%;background:{cut.color};display:inline-block;margin-top:3px;flex-shrink:0;box-shadow:0 0 8px {cut.color}88;"></i>
              <span><strong style="color:#f8fafc;">{cut.label}:</strong> {cut.meaning}</span>
            </div>
          {/each}
        </div>
        <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;padding-top:2px;font-size:11px;color:#94a3b8;">
          <span>Sin color en el mapa = debajo del umbral mínimo.</span>
          <button
            type="button"
            onclick={() => (legendHelpOpen = false)}
            style="padding:5px 12px;border-radius:8px;border:1px solid rgba(56,189,248,0.4);background:rgba(56,189,248,0.15);color:#e0f2fe;font-weight:600;cursor:pointer;"
          >
            Entendido
          </button>
        </div>
      </div>
    </div>
  {/if}
</footer>
