<script>
  import { LAYER_META } from "./geo.js";
  import Icon from "./Icon.svelte";
  import { formatSatFrameMeta } from "./satTime.js";

  const smallScreen = typeof window !== "undefined" && window.innerWidth < 700;
  // Temporarily hide extended hydro/dengue buttons while iterating on localhost.
  const SHOW_HYDRO_AEDES = false;
  // Align the floating legend card with the active layer button in the rail.
  let railEl = $state(null);
  let measuredLegendTop = $state(58);
  function syncLegendTop() {
    if (!railEl) return;
    const wrap = railEl.closest(".left-layers-wrap");
    if (!wrap) return;
    const btn = railEl.querySelector(".rail-btn.active") || railEl.querySelector(".rail-btn");
    if (!btn) return;
    const wrapRect = wrap.getBoundingClientRect();
    const btnRect = btn.getBoundingClientRect();
    measuredLegendTop = Math.max(8, Math.round(btnRect.top - wrapRect.top));
  }
  $effect(() => {
    void layer;
    void satVisible;
    void narrow;
    void railEl;
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(syncLegendTop);
    } else {
      syncLegendTop();
    }
  });
  const legendTop = $derived(measuredLegendTop);
  let threatLegendOpen = $state(!smallScreen);
  let stormLegendOpen = $state(!smallScreen);
  let windLegendOpen = $state(!smallScreen);
  let rainLegendOpen = $state(!smallScreen);
  let hailLegendOpen = $state(!smallScreen);
  let raudalLegendOpen = $state(!smallScreen);
  let satLegendOpen = $state(!smallScreen);

  const LAYER_TOOLTIPS = {
    threat: {
      title: "Amenaza combinada",
      desc: "Resume en un vistazo dónde hay mayor riesgo de lluvia, tormenta, viento, granizo o raudal.",
    },
    rain: {
      title: "Lluvia intensa",
      desc: "Muestra dónde puede llover fuerte (mm/h) y la probabilidad de lluvias intensas.",
    },
    storm: {
      title: "Convección / tormentas",
      desc: "Indica si el ambiente favorece tormentas eléctricas organizadas (no mide cantidad de lluvia).",
    },
    wind_gust: {
      title: "Viento y ráfagas",
      desc: "Muestra la fuerza esperada de las ráfagas (km/h) y riesgo de vientos dañinos.",
    },
    hail_proxy: {
      title: "Potencial de granizo",
      desc: "Estima zonas con condiciones atmosféricas favorables para caída de granizo (sin radar Doppler).",
    },
    flash_flood: {
      title: "Raudal urbano",
      desc: "Señala calles, arroyos y puntos bajos con riesgo de escurrimiento peligroso.",
    },
    flow: {
      title: "Flujo de viento",
      desc: "Activa o oculta las líneas animadas que muestran la dirección del viento en superficie.",
    },
    stations: {
      title: "Estaciones meteorológicas",
      desc: "Muestra u oculta los pines de estaciones DMH, METAR/ASOS y estaciones regionales. Apagalas si tapan el mapa.",
    },
    sat: {
      title: "Satélite GOES-19 + GLM",
      desc: "Imagen infrarroja actual (~10 min) de tope de nubes frías y descargas eléctricas en tiempo real.",
    },
    aedes: {
      title: "Riesgo Aedes (7–14d)",
      desc: "Mapa departamental de idoneidad térmica e hídrica para Aedes aegypti. Hacé clic en un departamento.",
    },
    hydro: {
      title: "Ríos PY / PR (7d)",
      desc: "Estaciones fluviales sobre los ríos Paraguay y Paraná con pronóstico de caudal a 7 días.",
    },
  };
  let hoveredLayer = $state(null);
  let tooltipTop = $state(58);
  let hoveredAction = $state(null);
  let actionTooltipTop = $state(58);
  function hoverTooltipsAvailable() {
    return (
      typeof window === "undefined" ||
      typeof window.matchMedia !== "function" ||
      window.matchMedia("(hover: hover) and (pointer: fine)").matches
    );
  }
  function showTooltip(key, event) {
    if (!hoverTooltipsAvailable()) return;
    if (event?.type === "focus" && !event.currentTarget?.matches?.(":focus-visible")) return;
    hoveredAction = null;
    hoveredLayer = key;
    const rect = event.currentTarget?.getBoundingClientRect();
    const wrapRect = event.currentTarget?.closest(".left-layers-wrap")?.getBoundingClientRect();
    if (rect && wrapRect) {
      tooltipTop = Math.max(8, rect.top - wrapRect.top);
    }
  }
  function hideTooltip() {
    hoveredLayer = null;
  }
  // Action buttons are passed in as a snippet; delegate hover/focus so they
  // share the exact same description tooltip as the layer buttons.
  function showActionTooltip(event) {
    if (!hoverTooltipsAvailable()) return;
    const btn = event.target?.closest?.(".rail-btn");
    if (event?.type === "focusin" && !btn?.matches?.(":focus-visible")) return;
    const title = btn?.dataset?.tipTitle;
    if (!btn || !title) return;
    hoveredLayer = null;
    hoveredAction = { title, desc: btn.dataset.tipDesc || "" };
    const rect = btn.getBoundingClientRect();
    const wrapRect = btn.closest(".left-layers-wrap")?.getBoundingClientRect();
    if (rect && wrapRect) {
      actionTooltipTop = Math.max(8, rect.top - wrapRect.top);
    }
  }
  function hideActionTooltip(event) {
    const to = event?.relatedTarget;
    if (to && event.currentTarget?.contains?.(to)) return;
    hoveredAction = null;
  }

  // On phones the rail becomes a thumb-reachable bottom sheet; desktop keeps
  // the vertical rail on the right edge. Mirrors the `max-width: 700px` query.
  let narrow = $state(typeof window !== "undefined" && window.innerWidth <= 700);
  let closeBtn = $state(null);

  $effect(() => {
    if (typeof window === "undefined") return;
    const mq = window.matchMedia("(max-width: 700px)");
    narrow = mq.matches;
    const onChange = (event) => (narrow = event.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  });

  // Move focus into the sheet when it opens on a narrow screen.
  $effect(() => {
    if (!layersOpen || !narrow) return;
    queueMicrotask(() => closeBtn?.focus({ preventScroll: true }));
  });

  function closePanel() {
    if (!layersOpen) return;
    layersOpen = false;
  }

  // Selecting a layer activates it and opens its interpretation card; tapping the active layer toggles it.
  function selectLayer(next) {
    hoveredLayer = null;
    hoveredAction = null;
    if (layer === next) {
      layersOpen = !layersOpen;
    } else {
      layer = next;
      layersOpen = true;
    }
    if (!narrow) return;
    if (next === "threat") threatLegendOpen = true;
    if (next === "rain") rainLegendOpen = true;
    if (next === "storm") stormLegendOpen = true;
    if (next === "wind_gust") windLegendOpen = true;
    if (next === "hail_proxy") hailLegendOpen = true;
    if (next === "flash_flood") raudalLegendOpen = true;
  }

  function handlePanelKeydown(event) {
    if (narrow && event.key === "Escape") {
      event.stopPropagation();
      closePanel();
    }
  }

  let {
    layersOpen = $bindable(false),
    domain = "focus_py",
    layer = $bindable("threat"),
    showFullField = $bindable(false),
    raudalPointsVisible = $bindable(false),
    windMode = $bindable("speed"),
    rainMode = $bindable("rate"),
    stormMode = $bindable("cape"),
    raudalMode = $bindable("risk"),
    particlesEnabled = $bindable(true),
    satVisible = false,
    satAvailable = false,
    satGlmAvailable = false,
    satIrVersion = "",
    satFrames = [],
    satFrameIdx = $bindable(-1),
    satCadenceMin = 30,
    satPlaying = false,
    satSpeedMs = 450,
    satOpacity = $bindable(1.0),
    goesMotion = null,
    onToggleSatPlay = () => {},
    onStopSatPlay = () => {},
    onSetSatSpeed = () => {},
    onJumpSatLatest = () => {},
    stationsVisible = false,
    reportsVisible = $bindable(true),
    aedesVisible = $bindable(false),
    hydroVisible = $bindable(false),
    aedesAvailable = false,
    hydroAvailable = false,
    reportsCount = 0,
    sheetOpen = false,
    actions = null,
    fabOpen = false,
    onSwitchDomain = () => {},
    onToggleSatellite = () => {},
    onToggleStations = () => {},
    onToggleReports = () => {},
  } = $props();

  const satMeta = $derived(
    formatSatFrameMeta(satFrames, satFrameIdx, satIrVersion, Date.now(), satCadenceMin)
  );
</script>

<div class="left-layers-wrap" class:layers-open={layersOpen} class:fab-open={fabOpen}>
  <nav bind:this={railEl} class="layer-rail" class:sheet-open={sheetOpen} aria-label="Capas meteorológicas">
      <button
        class="rail-btn"
        class:active={layer === "threat"}
        onclick={() => selectLayer("threat")}
        onmouseenter={(e) => showTooltip("threat", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("threat", e)}
        onblur={hideTooltip}
        aria-label="Amenaza combinada: máximo de lluvia, convección, viento, granizo y raudal"
      >
        <span class="ico"><Icon name="threat" size={16} /></span><span class="lbl">Riesgo</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "rain"}
        onclick={() => selectLayer("rain")}
        onmouseenter={(e) => showTooltip("rain", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("rain", e)}
        onblur={hideTooltip}
        aria-label="Lluvia intensa: probabilidad GEFS de lluvia ≥15 mm/h, no convección"
      >
        <span class="ico"><Icon name="rain" size={16} /></span><span class="lbl">Lluvia</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "storm"}
        onclick={() => selectLayer("storm")}
        onmouseenter={(e) => showTooltip("storm", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("storm", e)}
        onblur={hideTooltip}
        aria-label="Convección: probabilidad de tormenta organizada, no cantidad de lluvia"
      >
        <span class="ico"><Icon name="storm" size={16} /></span><span class="lbl">Tormenta</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "wind_gust"}
        onclick={() => selectLayer("wind_gust")}
        onmouseenter={(e) => showTooltip("wind_gust", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("wind_gust", e)}
        onblur={hideTooltip}
        aria-label="Capa de ráfagas de viento"
      >
        <span class="ico"><Icon name="wind" size={16} /></span><span class="lbl">Viento</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "hail_proxy"}
        onclick={() => selectLayer("hail_proxy")}
        onmouseenter={(e) => showTooltip("hail_proxy", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("hail_proxy", e)}
        onblur={hideTooltip}
        aria-label="Capa de potencial de granizo"
      >
        <span class="ico"><Icon name="hail" size={16} /></span><span class="lbl">Granizo</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "flash_flood"}
        onclick={() => selectLayer("flash_flood")}
        onmouseenter={(e) => showTooltip("flash_flood", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("flash_flood", e)}
        onblur={hideTooltip}
        aria-label="Capa de riesgo de raudal"
      >
        <span class="ico"><Icon name="flood" size={16} /></span><span class="lbl">Raudal</span>
      </button>
      <div class="rail-sep"></div>
      <button
        class="rail-btn"
        class:active={stationsVisible}
        onclick={() => onToggleStations()}
        onmouseenter={(e) => showTooltip("stations", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("stations", e)}
        onblur={hideTooltip}
        aria-pressed={stationsVisible}
        aria-label={stationsVisible ? "Ocultar estaciones meteorológicas" : "Mostrar estaciones meteorológicas"}
      >
        <span class="ico"><Icon name="stations" size={16} /></span><span class="lbl">Estac.</span>
      </button>
      <button
        class="rail-btn"
        class:active={particlesEnabled}
        onclick={() => (particlesEnabled = !particlesEnabled)}
        onmouseenter={(e) => showTooltip("flow", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("flow", e)}
        onblur={hideTooltip}
        aria-label="Mostrar u ocultar flujo de viento"
      >
        <span class="ico"><Icon name="flow" size={16} /></span><span class="lbl">Viento ↝</span>
      </button>
      <button
        class="rail-btn"
        class:active={satVisible}
        onclick={onToggleSatellite}
        onmouseenter={(e) => showTooltip("sat", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("sat", e)}
        onblur={hideTooltip}
        disabled={!satAvailable}
        aria-label={satAvailable ? "Satélite GOES-19 IR y rayos GLM" : "Satélite no disponible"}
      >
        <span class="ico"><Icon name="satellite" size={16} /></span><span class="lbl">Satélite</span>
      </button>
      {#if SHOW_HYDRO_AEDES}
      <button
        class="rail-btn"
        class:active={aedesVisible}
        onclick={() => (aedesVisible = !aedesVisible)}
        onmouseenter={(e) => showTooltip("aedes", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("aedes", e)}
        onblur={hideTooltip}
        disabled={!aedesAvailable}
        aria-label={aedesAvailable ? "Mapa de riesgo bioclimático Aedes (7–14d)" : "Capa Aedes no disponible"}
      >
        <span class="ico" aria-hidden="true">🦟</span><span class="lbl">Dengue</span>
      </button>
      <button
        class="rail-btn"
        class:active={hydroVisible}
        onclick={() => (hydroVisible = !hydroVisible)}
        onmouseenter={(e) => showTooltip("hydro", e)}
        onmouseleave={hideTooltip}
        onfocus={(e) => showTooltip("hydro", e)}
        onblur={hideTooltip}
        disabled={!hydroAvailable}
        aria-label={hydroAvailable ? "Estaciones fluviales ríos Paraguay y Paraná (7d)" : "Capa hidrológica no disponible"}
      >
        <span class="ico" aria-hidden="true">🌊</span><span class="lbl">Ríos</span>
      </button>
      {/if}
  </nav>

  {#if actions}
    <div
      class="rail-actions"
      role="group"
      aria-label="Acciones del mapa"
      onmouseover={showActionTooltip}
      onmouseout={hideActionTooltip}
      onfocusin={showActionTooltip}
      onfocusout={hideActionTooltip}
    >
      <div class="rail-sep" aria-hidden="true"></div>
      {@render actions()}
    </div>
  {/if}

  {#if hoveredLayer && LAYER_TOOLTIPS[hoveredLayer]}
    <div class="rail-tooltip" role="tooltip" style={`top:${tooltipTop}px`}>
      <strong>{LAYER_TOOLTIPS[hoveredLayer].title}</strong>
      <p>{LAYER_TOOLTIPS[hoveredLayer].desc}</p>
    </div>
  {:else if hoveredAction}
    <div class="rail-tooltip" role="tooltip" style={`top:${actionTooltipTop}px`}>
      <strong>{hoveredAction.title}</strong>
      <p>{hoveredAction.desc}</p>
    </div>
  {/if}

  {#if layersOpen}
    <!-- Legend & sub-mode panel: always floating beside the rail without blocking the map. -->
    <div
      class="layers-panel"
      onkeydown={handlePanelKeydown}
    >

    <div class="legend-stack" style={`--legend-top:${legendTop}px`}>
      {#if layer === "threat"}
        <aside class="sat-legend" class:collapsed={!threatLegendOpen} aria-label="Leyenda de amenaza combinada">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (threatLegendOpen = !threatLegendOpen)}
            aria-expanded={threatLegendOpen}
          >
            <span class="sat-legend-title"><span class="legend-icon"><Icon name="threat" size={13} /></span><span class="legend-label"> Amenaza</span></span>
            <span class="sat-legend-sub">índice combinado 0–100</span>
            <span class="sat-chev" aria-hidden="true">{threatLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if threatLegendOpen}
          <div class="sat-legend-body">
            <div class="legend-easy">
              <strong>Lectura fácil</strong>
              <p>Muestra dónde hay mayor riesgo combinando lluvia, tormenta, viento, granizo y raudal. Si ves ocre o rojo, abrí esa capa específica para saber qué lo causa.</p>
            </div>
            <ul class="sat-rows">
              {#each LAYER_META.threat.cuts as cut}
                <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
              {/each}
            </ul>
            <p class="sat-note">Máximo de las 5 capas. Valores &lt;30 se ocultan para dejar el mapa limpio.</p>
          </div>
          {/if}
        </aside>
      {/if}
      {#if layer === "rain"}
        <aside class="sat-legend" class:collapsed={!rainLegendOpen} aria-label="Leyenda de lluvia">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (rainLegendOpen = !rainLegendOpen)}
            aria-expanded={rainLegendOpen}
          >
            <span class="sat-legend-title"><span class="legend-icon"><Icon name="rain" size={13} /></span><span class="legend-label"> Lluvia</span></span>
            <span class="sat-legend-sub">intensidad mm/h · probabilidad después</span>
            <span class="sat-chev" aria-hidden="true">{rainLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if rainLegendOpen}
          <div class="sat-legend-body">
            <div class="legend-easy">
              <strong>Lectura fácil</strong>
              <p>Indica qué tan fuerte puede llover en tu zona (mm/h) o qué probabilidad hay de lluvia intensa (≥15 mm/h).</p>
            </div>
            <div class="bm-tabs" style="margin-bottom:6px;">
              <button class="bm-tab" class:active={rainMode === "rate"} type="button" onclick={() => { rainMode = "rate"; }}>
                Lluvia mm/h
              </button>
              <button class="bm-tab" class:active={rainMode === "prob"} type="button" onclick={() => { rainMode = "prob"; }}>
                Probabilidad
              </button>
            </div>
            {#if rainMode === "prob"}
              <ul class="sat-rows">
                {#each LAYER_META.rain.cuts as cut}
                  <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">P(≥15 mm/h). Pronóstico GFS (no es radar en tiempo real). Para tormentas ahora, activá <strong>Satélite</strong>.</p>
            {:else}
              <ul class="sat-rows">
                {#each LAYER_META.rain_rate.cuts as cut}
                  <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">Pronóstico GFS 0.25° (no es radar en tiempo real). Para tormentas ahora, activá <strong>Satélite</strong>.</p>
            {/if}
          </div>
          {/if}
        </aside>
      {/if}
      {#if layer === "storm"}
        <aside class="sat-legend" class:collapsed={!stormLegendOpen} aria-label="Leyenda de convección">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (stormLegendOpen = !stormLegendOpen)}
            aria-expanded={stormLegendOpen}
          >
            <span class="sat-legend-title"><span class="legend-icon"><Icon name="storm" size={13} /></span><span class="legend-label"> Convección</span></span>
            <span class="sat-legend-sub">ambiente CAPE · probabilidad después</span>
            <span class="sat-chev" aria-hidden="true">{stormLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if stormLegendOpen}
          <div class="sat-legend-body">
            <div class="legend-easy">
              <strong>Lectura fácil</strong>
              <p>Muestra si hay energía atmosférica para tormentas eléctricas organizadas. No mide cuántos milímetros va a llover.</p>
            </div>
            <div class="bm-tabs" style="margin-bottom:6px;">
              <button class="bm-tab" class:active={stormMode === "cape"} type="button" onclick={() => { stormMode = "cape"; }}>
                CAPE J/kg
              </button>
              <button class="bm-tab" class:active={stormMode === "prob"} type="button" onclick={() => { stormMode = "prob"; }}>
                Probabilidad
              </button>
            </div>
            {#if stormMode === "prob"}
              <ul class="sat-rows">
                {#each LAYER_META.storm.cuts as cut}
                  <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">Tormenta organizada.</p>
            {:else}
              <ul class="sat-rows">
                {#each LAYER_META.storm_cape.cuts as cut}
                  <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">Ambiente, no intensidad. No calibrado.</p>
            {/if}
          </div>
          {/if}
        </aside>
      {/if}
      {#if layer === "wind_gust"}
        <aside class="sat-legend wind-legend" class:collapsed={!windLegendOpen} aria-label="Leyenda de viento">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (windLegendOpen = !windLegendOpen)}
            aria-expanded={windLegendOpen}
          >
            <span class="sat-legend-title"><span class="legend-icon"><Icon name="wind" size={13} /></span><span class="legend-label"> Viento</span></span>
            <span class="sat-legend-sub">velocidad km/h · probabilidad después</span>
            <span class="sat-chev" aria-hidden="true">{windLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if windLegendOpen}
            <div class="sat-legend-body">
              <div class="legend-easy">
                <strong>Lectura fácil</strong>
                <p>Muestra la velocidad esperada de ráfagas en superficie (km/h). A partir de 60 km/h puede mover ramas y chapas.</p>
              </div>
              <div class="bm-tabs" style="margin-bottom:6px;">
                <button
                  class="bm-tab"
                  class:active={windMode === "speed"}
                  type="button"
                  onclick={() => { windMode = "speed"; }}
                >
                  Velocidad km/h
                </button>
                <button
                  class="bm-tab"
                  class:active={windMode !== "speed"}
                  type="button"
                  onclick={() => { windMode = "prob"; }}
                >
                  Probabilidad ≥70%
                </button>
              </div>
              {#if windMode === "speed"}
                <ul class="sat-rows">
                  {#each LAYER_META.wind_speed.cuts as cut}
                    <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                  {/each}
                </ul>
                <p class="sat-note">GFS · km/h · no calibrada.</p>
              {:else}
                <ul class="sat-rows">
                  {#each LAYER_META.wind_gust.cuts as cut}
                    <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                  {/each}
                </ul>
                <p class="sat-note">P(≥70 km/h). % ≠ km/h.</p>
              {/if}
            </div>
          {/if}
        </aside>
      {/if}
      {#if layer === "hail_proxy"}
        <aside class="sat-legend" class:collapsed={!hailLegendOpen} aria-label="Leyenda de granizo">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (hailLegendOpen = !hailLegendOpen)}
            aria-expanded={hailLegendOpen}
          >
            <span class="sat-legend-title"><span class="legend-icon"><Icon name="hail" size={13} /></span><span class="legend-label"> Granizo*</span></span>
            <span class="sat-legend-sub">potencial sin radar Doppler</span>
            <span class="sat-chev" aria-hidden="true">{hailLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if hailLegendOpen}
            <div class="sat-legend-body">
              <div class="legend-easy">
                <strong>Lectura fácil</strong>
                <p>Estima dónde las nubes tienen condiciones para formar granizo. Es un indicador preventivo; no confirma caída en tierra.</p>
              </div>
              <ul class="sat-rows">
                {#each LAYER_META.hail_proxy.cuts as cut}
                  <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">Proxy termodinámico (sin radar Doppler en Paraguay).</p>
            </div>
          {/if}
        </aside>
      {/if}
    {#if layer === "flash_flood"}
      <aside class="sat-legend raudal-legend" class:collapsed={!raudalLegendOpen} aria-label="Leyenda del piloto de raudal">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (raudalLegendOpen = !raudalLegendOpen)}
          aria-expanded={raudalLegendOpen}
        >
          <span class="sat-legend-title"><span class="legend-icon"><Icon name="flood" size={13} /></span><span class="legend-label"> Raudal</span></span>
          <span class="sat-legend-sub">Asunción + Gran Asunción · diagnóstico</span>
          <span class="sat-chev" aria-hidden="true">{raudalLegendOpen ? "▾" : "▸"}</span>
        </button>
        {#if raudalLegendOpen}
          <div class="sat-legend-body">
            <div class="legend-easy">
              <strong>Lectura fácil</strong>
              <p>Calles y arroyos urbanos donde el agua puede acumularse con fuerza. Verde: tranquilo · amarillo: prestá atención · naranja: preparate · rojo: resguardate, no cruces.</p>
            </div>
            <div class="bm-tabs" style="margin-bottom:6px;">
              <button
                class="bm-tab"
                class:active={raudalMode === "risk"}
                type="button"
                onclick={() => { raudalMode = "risk"; }}
              >
                Riesgo
              </button>
              <button
                class="bm-tab"
                class:active={raudalMode === "depth"}
                type="button"
                onclick={() => { raudalMode = "depth"; }}
              >
                Profundidad m
              </button>
            </div>
            {#if raudalMode === "risk"}
              <div class="legend-group-title">Calles · riesgo</div>
              <ul class="sat-rows">
                <li><i class="line-swatch" style="background:#38bdf8"></i> Sin señal (azul tenue)</li>
                <li><i class="line-swatch" style="background:#eab308"></i> Prestá atención (amarillo)</li>
                <li><i class="line-swatch" style="background:#f97316"></i> Preparate (naranja)</li>
                <li><i class="line-swatch" style="background:#ef4444"></i> Resguardate (rojo)</li>
              </ul>
              <div class="legend-group-title">Referencia</div>
              <ul class="sat-rows">
                <li><i class="dot" style="background:#f59e0b;box-shadow:none"></i> Ancla histórica de raudal</li>
                <li><i class="dot" style="background:transparent;border:2px solid #f97316;box-shadow:none"></i> Estela observada 90 min</li>
              </ul>
              <button
                class="bm-tab"
                type="button"
                class:active={raudalPointsVisible && reportsVisible}
                style="width:100%;margin-bottom:6px;text-align:left;white-space:normal;line-height:1.25;"
                onclick={() => {
                  raudalPointsVisible = true;
                  if (!reportsVisible) onToggleReports();
                }}
              >
                🚧 Tránsito y raudales
              </button>
              <label class="legend-toggle">
                <input type="checkbox" bind:checked={raudalPointsVisible} />
                Mostrar SEN y facilidades
              </label>
              {#if raudalPointsVisible}
                <ul class="sat-rows">
                  <li><i class="dot" style="background:#ef4444;box-shadow:none"></i> Punto crítico SEN</li>
                  <li><i class="dot" style="background:#a78bfa;box-shadow:none"></i> Escuela / facultad</li>
                  <li><i class="dot" style="background:#f472b6;box-shadow:none"></i> Hospital / salud</li>
                  <li><i class="dot" style="background:#facc15;box-shadow:none"></i> Energía</li>
                </ul>
              {/if}
              <p class="sat-note">Diagnóstico 1D, no calibrado. La estela reciente muestra observaciones de hasta 90 min; no es un aviso.</p>
            {:else}
              <div class="legend-group-title">Profundidad de calle</div>
              <ul class="sat-rows">
                {#each LAYER_META.raudal_depth.cuts as cut}
                  <li><i class="line-swatch" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">Corredores prioritarios de Asunción y Gran Asunción. No es modelo hidráulico.</p>
            {/if}
          </div>
        {/if}
      </aside>
    {/if}
    {#if satVisible}
      <aside class="sat-legend sat-rail-aligned" class:collapsed={!satLegendOpen} aria-label="Leyenda del satélite GOES-19">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (satLegendOpen = !satLegendOpen)}
          aria-expanded={satLegendOpen}
        >
          <span class="sat-legend-title"><span class="legend-icon"><Icon name="satellite" size={13} /></span><span class="legend-label"> GOES-19</span></span>
          <span class="sat-legend-sub">cima de nubes</span>
          <span class="sat-chev" aria-hidden="true">{satLegendOpen ? "▾" : "▸"}</span>
        </button>
        {#if satLegendOpen}
          <div class="sat-legend-body">
            <div class="legend-easy">
              <strong>Lectura fácil</strong>
              {#if satMeta.isLatest}
                <p>
                  Muestra nubes de tormenta reales captadas por satélite
                  ({satMeta.relativeLabel.toLowerCase()}) y rayos detectados en vivo. Se abre en la
                  última imagen; usá <strong>Play/Bucle</strong> para ver la tendencia.
                </p>
              {:else}
                <p>Cuadro histórico del <strong>{satMeta.dayLabel} {satMeta.pyTime} PY</strong> ({satMeta.relativeLabel.toLowerCase()}).</p>
              {/if}
              {#if goesMotion && Number.isFinite(Number(goesMotion.speed_kmh))}
                <p style="margin-top:4px;color:var(--accent);font-weight:600;">
                  Desplazamiento: {Math.round(Number(goesMotion.speed_kmh))} km/h {goesMotion.compass || ""}
                </p>
              {/if}
            </div>
              <div style="display:flex;flex-direction:column;gap:5px;margin-bottom:7px;padding:6px 7px;border-radius:8px;background:rgba(255,255,255,0.04);border:1px solid var(--border);">
                <div style="display:flex;align-items:center;justify-content:space-between;gap:6px;">
                  <span style="font-size:10px;font-weight:600;color:var(--muted);text-transform:uppercase;letter-spacing:0.04em;">
                    {satFrames.length > 1 ? `Historial (${satMeta.spanLabel} · c/${satCadenceMin}m)` : `En vivo (~${satCadenceMin}m)`}
                  </span>
                  <span class="mono-num" style="font-size:10.5px;font-weight:600;color:var(--text);">
                    {satMeta.valid ? `${satMeta.dayLabel} ${satMeta.pyTime} PY · ${satMeta.utcTime} UTC` : `En vivo (~${satCadenceMin}m)`}
                  </span>
                </div>
                {#if satFrames.length > 1}
                  <div style="display:flex;align-items:center;gap:4px;">
                    <button
                      type="button"
                      class="bm-tab"
                      style="padding:3px 6px;font-size:10.5px;display:inline-flex;align-items:center;gap:3px;"
                      onclick={onToggleSatPlay}
                    >
                      <Icon name={satPlaying ? "pause" : "play"} size={11} />
                      {satPlaying ? "Pausar" : "Bucle"}
                    </button>
                    <button
                      type="button"
                      class="bm-tab"
                      style="padding:2px 6px;font-size:11px;"
                      aria-label="Cuadro anterior"
                      onclick={() => {
                        onStopSatPlay();
                        const cur = satFrameIdx >= 0 ? satFrameIdx : satFrames.length - 1;
                        satFrameIdx = (cur - 1 + satFrames.length) % satFrames.length;
                      }}
                    >‹</button>
                    <input
                      type="range"
                      min="0"
                      max={satFrames.length - 1}
                      step="1"
                      value={satFrameIdx >= 0 ? satFrameIdx : satFrames.length - 1}
                      oninput={(e) => {
                        onStopSatPlay();
                        satFrameIdx = Number(e.currentTarget.value);
                      }}
                      aria-label="Cuadro temporal del satélite GOES-19"
                      style="flex:1;min-width:0;"
                    />
                    <button
                      type="button"
                      class="bm-tab"
                      style="padding:2px 6px;font-size:11px;"
                      aria-label="Cuadro siguiente"
                      onclick={() => {
                        onStopSatPlay();
                        const cur = satFrameIdx >= 0 ? satFrameIdx : satFrames.length - 1;
                        satFrameIdx = (cur + 1) % satFrames.length;
                      }}
                    >›</button>
                  </div>
                  <div class="mono-num" style="display:flex;align-items:center;justify-content:space-between;gap:6px;font-size:9.5px;color:var(--muted);">
                    <span>{satMeta.startLabel}</span>
                    <span>{satMeta.indexLabel}</span>
                    <span>{satMeta.endLabel}</span>
                  </div>
                  <div style="display:flex;align-items:center;justify-content:space-between;gap:4px;margin-top:1px;">
                    <div style="display:flex;align-items:center;gap:3px;">
                      <span style="font-size:9.5px;color:var(--muted);">Vel:</span>
                      {#each [{ label: "0.5×", ms: 650 }, { label: "1×", ms: 450 }, { label: "2×", ms: 220 }] as opt}
                        <button
                          type="button"
                          class="bm-tab"
                          style="padding:1px 5px;font-size:9.5px;{satSpeedMs === opt.ms ? 'background:rgba(91,155,213,0.22);border-color:rgba(91,155,213,0.55);color:var(--text);' : ''}"
                          onclick={() => onSetSatSpeed(opt.ms)}
                        >{opt.label}</button>
                      {/each}
                    </div>
                    {#if !satMeta.isLatest}
                      <button
                        type="button"
                        class="bm-tab"
                        style="padding:1px 6px;font-size:9.5px;color:var(--accent);border-color:rgba(91,155,213,0.45);"
                        onclick={onJumpSatLatest}
                      >
                        Ir al vivo
                      </button>
                    {/if}
                  </div>
                  <div style="display:flex;align-items:center;gap:6px;margin-top:2px;">
                    <span style="font-size:9.5px;color:var(--muted);white-space:nowrap;">Opacidad</span>
                    <input
                      type="range"
                      min="0.4"
                      max="1"
                      step="0.05"
                      value={satOpacity}
                      oninput={(e) => (satOpacity = Number(e.currentTarget.value))}
                      aria-label="Opacidad de la capa satelital"
                      style="flex:1;min-width:0;"
                    />
                    <span class="mono-num" style="font-size:9.5px;color:var(--muted);min-width:28px;text-align:right;">
                      {Math.round(satOpacity * 100)}%
                    </span>
                  </div>
                  {#if !satMeta.isLatest && satGlmAvailable}
                    <span style="font-size:9.5px;color:var(--sev-mod);line-height:1.25;">
                      Rayos GLM atenuados: solo muestran los últimos 2 min en vivo.
                    </span>
                  {/if}
                {:else}
                  <span style="font-size:10px;color:var(--muted);line-height:1.3;">
                    Cuadro único en vivo. El servidor de origen aún no expone el historial de 3h (/api/goes/frames.json).
                  </span>
                {/if}
              </div>
            <div class="sat-bar" aria-hidden="true"></div>
            <div class="sat-ticks" aria-hidden="true">
              <span>−15 °C</span>
              <span>−35</span>
              <span>−52</span>
              <span>−68</span>
            </div>
            <ul class="sat-rows">
              <li><i class="sw sw-blue"></i> Nubes medias</li>
              <li><i class="sw sw-yellow"></i> Convección</li>
              <li><i class="sw sw-red"></i> Topes fríos</li>
              <li><i class="sw sw-magenta"></i> Overshooting</li>
              <li><i class="dot"></i> Rayo GLM (2 min)</li>
            </ul>
            <p class="sat-note">No es lluvia ni radar. Imagen actual ~10 min.</p>
          </div>
        {/if}
      </aside>
    {/if}
    </div>
    </div>
  {/if}
</div>
