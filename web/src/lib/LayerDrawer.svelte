<script>
  let {
    layersOpen = $bindable(false),
    domain = "macro_sa",
    layer = $bindable("rain"),
    showFullField = $bindable(false),
    particlesEnabled = $bindable(true),
    satVisible = false,
    satAvailable = false,
    stationsVisible = false,
    sheetOpen = false,
    onSwitchDomain = () => {},
    onToggleSatellite = () => {},
    onToggleStations = () => {},
  } = $props();
</script>

<div class="left-layers-wrap">
  <button
    class="circle-icon-btn"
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
    <div class="domain-toggle" role="group" aria-label="Alcance del mapa">
      <button
        class="domain-btn"
        class:active={domain === "focus_py"}
        onclick={() => onSwitchDomain("focus_py")}
        title="Grilla fina de Paraguay (165×165)"
      >
        🇵🇾 Paraguay
      </button>
      <button
        class="domain-btn"
        class:active={domain === "macro_sa"}
        onclick={() => onSwitchDomain("macro_sa")}
        title="Grilla regional de Sudamérica (96×138)"
      >
        🌎 Sudamérica
      </button>
    </div>
    <nav class="layer-rail" class:sheet-open={sheetOpen} aria-label="Capas meteorológicas">
      <button
        class="rail-btn"
        class:active={layer === "rain"}
        onclick={() => (layer = "rain")}
        aria-label="Capa de lluvia intensa"
        title="Lluvia intensa"
      >
        <span class="ico">🌧</span><span class="lbl">Lluvia</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "storm"}
        onclick={() => (layer = "storm")}
        aria-label="Capa de tormentas y convección"
        title="Tormenta"
      >
        <span class="ico">⛈</span><span class="lbl">Torm</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "wind_gust"}
        onclick={() => (layer = "wind_gust")}
        aria-label="Capa de ráfagas de viento"
        title="Viento / ráfagas"
      >
        <span class="ico">💨</span><span class="lbl">Viento</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "hail_proxy"}
        onclick={() => (layer = "hail_proxy")}
        aria-label="Capa de potencial de granizo"
        title="Granizo (proxy sin radar)"
      >
        <span class="ico">🧊</span><span class="lbl">Granizo</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "flash_flood"}
        onclick={() => (layer = "flash_flood")}
        aria-label="Capa de riesgo de raudal"
        title="Raudal urbano"
      >
        <span class="ico">🌊</span><span class="lbl">Raudal</span>
      </button>
      <button
        class="rail-btn"
        class:active={showFullField}
        onclick={() => (showFullField = !showFullField)}
        aria-label="Mostrar u ocultar los valores bajos del campo"
        title="Mostrar también los valores bajos del campo, no solo los que superan el umbral"
      >
        <span class="ico">▦</span><span class="lbl">Campo</span>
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
        <span class="ico">🛰</span><span class="lbl">Sat</span>
      </button>
      <button
        class="rail-btn"
        class:active={stationsVisible}
        onclick={onToggleStations}
        aria-label="Mostrar u ocultar estaciones"
        title="Estaciones de superficie"
      >
        <span class="ico">📡</span><span class="lbl">Estac</span>
      </button>
    </nav>

    {#if satVisible}
      <aside class="sat-legend" aria-label="Leyenda del satélite GOES-19">
        <div class="sat-legend-head">
          <strong>🛰 IR GOES-19</strong>
          <span>cima de nubes</span>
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
      </aside>
    {/if}
  {/if}
</div>
