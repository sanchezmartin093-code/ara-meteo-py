<script>
  import { LAYER_META } from "./geo.js";

  const smallScreen = typeof window !== "undefined" && window.innerWidth < 700;
  // Rail geometry: 58px is the first row; each button is 40px + 5px gap.
  const legendTop = $derived.by(() => {
    const base = 58;
    const row = 45;
    if (layer === "rain") return base + row;
    if (layer === "storm") return base + 2 * row;
    if (layer === "wind_gust") return base + 3 * row;
    if (layer === "flash_flood") return base + 5 * row;
    if (satVisible) return base + 7 * row + 10;
    return base;
  });
  let stormLegendOpen = $state(!smallScreen);
  let windLegendOpen = $state(!smallScreen);
  let rainLegendOpen = $state(!smallScreen);
  let raudalLegendOpen = $state(!smallScreen);
  let satLegendOpen = $state(!smallScreen);

  // On phones the rail becomes a thumb-reachable bottom sheet; desktop keeps
  // the vertical rail on the right edge. Mirrors the `max-width: 700px` query.
  let narrow = $state(typeof window !== "undefined" && window.innerWidth <= 700);
  let closeBtn = $state(null);
  let triggerBtn = $state(null);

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
    if (narrow) queueMicrotask(() => triggerBtn?.focus({ preventScroll: true }));
  }

  // Selecting a layer on a phone also reveals its legend inside the sheet.
  function selectLayer(next) {
    layer = next;
    if (!narrow) return;
    if (next === "rain") rainLegendOpen = true;
    if (next === "storm") stormLegendOpen = true;
    if (next === "wind_gust") windLegendOpen = true;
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
    domain = "macro_sa",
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
    stationsVisible = false,
    reportsVisible = $bindable(true),
    reportsCount = 0,
    sheetOpen = false,
    onSwitchDomain = () => {},
    onToggleSatellite = () => {},
    onToggleStations = () => {},
    onToggleReports = () => {},
  } = $props();
</script>

<div class="left-layers-wrap" class:layers-open={layersOpen}>
  <button
    class="circle-icon-btn"
    bind:this={triggerBtn}
    onclick={() => (layersOpen = !layersOpen)}
    aria-label="Mostrar u ocultar capas meteorológicas"
    title="Capas y herramientas"
  >
    <svg
      viewBox="0 0 24 24"
      width="20"
      height="20"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <polygon points="12 2 2 7 12 12 22 7 12 2" />
      <polyline points="2 17 12 22 22 17" />
      <polyline points="2 12 12 17 22 12" />
    </svg>
  </button>

  {#if layersOpen}
    {#if narrow}
      <button
        class="layers-sheet-backdrop"
        type="button"
        onclick={closePanel}
        aria-label="Cerrar capas meteorológicas"
      ></button>
    {/if}

    <!-- Rail + legend panel: bottom sheet on phones, unchanged rail on desktop. -->
    <div
      class="layers-panel"
      class:mobile-sheet={narrow}
      role={narrow ? "dialog" : undefined}
      aria-modal={narrow ? "true" : undefined}
      aria-label={narrow ? "Capas meteorológicas y leyenda" : undefined}
      onkeydown={handlePanelKeydown}
    >
      {#if narrow}
        <div class="sheet-head">
          <button class="sheet-handle" type="button" onclick={closePanel} aria-label="Cerrar capas meteorológicas">
            <span class="sheet-grip" aria-hidden="true"></span>
          </button>
          <span class="sheet-title">Capas</span>
          <button
            class="sheet-close"
            type="button"
            bind:this={closeBtn}
            onclick={closePanel}
            aria-label="Cerrar capas meteorológicas"
          >✕</button>
        </div>
      {/if}
      <nav class="layer-rail" class:sheet-open={sheetOpen} aria-label="Capas meteorológicas">
      <button
        class="rail-btn"
        class:active={layer === "threat"}
        onclick={() => selectLayer("threat")}
        aria-label="Amenaza combinada: máximo de lluvia, convección, viento, granizo y raudal"
        title="Amenaza — máximo de las cinco capas. Índice conservador, no probabilidad."
      >
        <span class="ico">⚠️</span><span class="lbl">{narrow ? "Amenaza" : "Amen."}</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "rain"}
        onclick={() => selectLayer("rain")}
        aria-label="Lluvia intensa: probabilidad GEFS de lluvia, no convección"
        title="Lluvia intensa — probabilidad GEFS de lluvia (≥1 mm/h, 31 miembros). No mide convección."
      >
        <span class="ico">🌧</span><span class="lbl">Lluvia</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "storm"}
        onclick={() => selectLayer("storm")}
        aria-label="Convección: probabilidad de tormenta organizada, no cantidad de lluvia"
        title="Convección — probabilidad de tormenta organizada (CAPE, shear, GOES/GLM). No es cantidad de lluvia."
      >
        <span class="ico">⛈</span><span class="lbl">{narrow ? "Convección" : "Convec."}</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "wind_gust"}
        onclick={() => selectLayer("wind_gust")}
        aria-label="Capa de ráfagas de viento"
        title="Viento / ráfagas"
      >
        <span class="ico">💨</span><span class="lbl">Viento</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "hail_proxy"}
        onclick={() => selectLayer("hail_proxy")}
        aria-label="Capa de potencial de granizo"
        title="Granizo (proxy sin radar)"
      >
        <span class="ico">🧊</span><span class="lbl">Granizo</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "flash_flood"}
        onclick={() => selectLayer("flash_flood")}
        aria-label="Capa de riesgo de raudal"
        title="Raudal urbano"
      >
        <span class="ico">🌊</span><span class="lbl">Raudal</span>
      </button>
      <div class="rail-sep"></div>
      <button
        class="rail-btn"
        class:active={particlesEnabled}
        onclick={() => (particlesEnabled = !particlesEnabled)}
        aria-label="Mostrar u ocultar flujo de viento"
        title="Flujo de viento"
      >
        <span class="ico">🌀</span><span class="lbl">Flujo</span>
      </button>
      <button
        class="rail-btn"
        class:active={satVisible}
        onclick={onToggleSatellite}
        disabled={!satAvailable}
        aria-label={satAvailable ? "Satélite GOES-19 IR y rayos GLM" : "Satélite no disponible"}
        title={satAvailable ? "Satélite GOES-19 IR + rayos GLM" : "El servidor no expone IR ni GLM"}
      >
        <span class="ico">🛰</span><span class="lbl">{narrow ? "Satélite" : "Sat"}</span>
      </button>
      <div class="rail-sep"></div>
      <button
        class="rail-btn"
        class:active={stationsVisible}
        onclick={onToggleStations}
        aria-label="Mostrar u ocultar estaciones"
        title="Estaciones DMH/METAR"
      >
        <span class="ico">📡</span><span class="lbl">{narrow ? "Estaciones" : "Est."}</span>
      </button>
      <button
        class="rail-btn"
        class:active={reportsVisible}
        onclick={onToggleReports}
        aria-label="Mostrar u ocultar reportes ciudadanos"
        title="Reportes ciudadanos (ESWD)"
      >
        <span class="ico">📸</span><span class="lbl">{narrow ? "Reportes" : "Rep."}</span>
        {#if reportsCount > 0}
          <span style="position:absolute;top:2px;right:4px;background:#eab308;color:#1e293b;border-radius:9px;font-size:9px;line-height:1;padding:2px 4px;font-weight:800;">{reportsCount}</span>
        {/if}
      </button>
    </nav>

    <div class="legend-stack" style={`--legend-top:${legendTop}px`}>
      {#if layer === "rain"}
        <aside class="sat-legend" class:collapsed={!rainLegendOpen} aria-label="Leyenda de lluvia">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (rainLegendOpen = !rainLegendOpen)}
            aria-expanded={rainLegendOpen}
          >
            <span class="sat-legend-title"><span class="legend-icon">💧</span><span class="legend-label"> Lluvia</span></span>
            <span class="sat-legend-sub">intensidad mm/h · probabilidad después</span>
            <span class="sat-chev" aria-hidden="true">{rainLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if rainLegendOpen}
          <div class="sat-legend-body">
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
              <p class="sat-note">P(≥1 mm/h). % ≠ mm/h.</p>
            {:else}
              <ul class="sat-rows">
                {#each LAYER_META.rain_rate.cuts as cut}
                  <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">GFS 0.25° · mm/h · no calibrada.</p>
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
            <span class="sat-legend-title"><span class="legend-icon">⛈</span><span class="legend-label"> Convección</span></span>
            <span class="sat-legend-sub">ambiente CAPE · probabilidad después</span>
            <span class="sat-chev" aria-hidden="true">{stormLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if stormLegendOpen}
          <div class="sat-legend-body">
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
            <span class="sat-legend-title"><span class="legend-icon">💨</span><span class="legend-label"> Viento</span></span>
            <span class="sat-legend-sub">velocidad km/h · probabilidad después</span>
            <span class="sat-chev" aria-hidden="true">{windLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if windLegendOpen}
            <div class="sat-legend-body">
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
    {#if layer === "flash_flood"}
      <aside class="sat-legend raudal-legend" class:collapsed={!raudalLegendOpen} aria-label="Leyenda del piloto de raudal">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (raudalLegendOpen = !raudalLegendOpen)}
          aria-expanded={raudalLegendOpen}
        >
          <span class="sat-legend-title"><span class="legend-icon">🌊</span><span class="legend-label"> Raudal</span></span>
          <span class="sat-legend-sub">piloto Mburicaó · diagnóstico</span>
          <span class="sat-chev" aria-hidden="true">{raudalLegendOpen ? "▾" : "▸"}</span>
        </button>
        {#if raudalLegendOpen}
          <div class="sat-legend-body">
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
                <li><i class="line-swatch" style="background:#eab308"></i> Precaución</li>
                <li><i class="line-swatch" style="background:#f97316"></i> Alto</li>
                <li><i class="line-swatch" style="background:#ef4444"></i> Crítico</li>
              </ul>
              <div class="legend-group-title">Referencia</div>
              <ul class="sat-rows">
                <li><i class="dot" style="background:#f59e0b;box-shadow:none"></i> Ancla histórica de raudal</li>
              </ul>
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
              <p class="sat-note">Diagnóstico 1D, no calibrado. No es un aviso.</p>
            {:else}
              <div class="legend-group-title">Profundidad de calle</div>
              <ul class="sat-rows">
                {#each LAYER_META.raudal_depth.cuts as cut}
                  <li><i class="line-swatch" style={`background:${cut.color}`}></i> {cut.label}</li>
                {/each}
              </ul>
              <p class="sat-note">Solo piloto Mburicaó. No es modelo hidráulico.</p>
            {/if}
          </div>
        {/if}
      </aside>
    {/if}
    {#if satVisible}
      <aside class="sat-legend" class:collapsed={!satLegendOpen} aria-label="Leyenda del satélite GOES-19">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (satLegendOpen = !satLegendOpen)}
          aria-expanded={satLegendOpen}
        >
          <span class="sat-legend-title"><span class="legend-icon">🛰</span><span class="legend-label"> GOES-19</span></span>
          <span class="sat-legend-sub">cima de nubes</span>
          <span class="sat-chev" aria-hidden="true">{satLegendOpen ? "▾" : "▸"}</span>
        </button>
        {#if satLegendOpen}
          <div class="sat-legend-body">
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
