<script>
  import { LAYER_META } from "./geo.js";

  let satLegendOpen = $state(true);
  let raudalLegendOpen = $state(true);
  let stormLegendOpen = $state(true);
  let windLegendOpen = $state(true);
  const STATION_NAMES = {
    SGAS: "Asunción",
    SGES: "Ciudad del Este",
    SARP: "Posadas",
    SARC: "Corrientes",
    SARE: "Resistencia",
  };
  const stationName = (id) => STATION_NAMES[id] || id;
  const firstEtaSpeed = $derived.by(() => {
    const match = String(etaVectors[0]?.eta_label || "").match(/([\d.]+)\s*km\/h/);
    return match ? match[1] : null;
  });

  let {
    layersOpen = $bindable(false),
    domain = "macro_sa",
    layer = $bindable("threat"),
    showFullField = $bindable(false),
    raudalPointsVisible = $bindable(false),
    windMode = $bindable("speed"),
    particlesEnabled = $bindable(true),
    satVisible = false,
    satAvailable = false,
    etaVectors = [],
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
    <nav class="layer-rail" class:sheet-open={sheetOpen} aria-label="Capas meteorológicas">
      <button
        class="rail-btn"
        class:active={layer === "threat"}
        onclick={() => (layer = "threat")}
        aria-label="Amenaza combinada: máximo de lluvia, convección, viento, granizo y raudal"
        title="Amenaza — máximo de las cinco capas. Índice conservador, no probabilidad."
      >
        <span class="ico">⚠️</span><span class="lbl">Amen.</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "rain"}
        onclick={() => (layer = "rain")}
        aria-label="Lluvia intensa: probabilidad GEFS de lluvia, no convección"
        title="Lluvia intensa — probabilidad GEFS de lluvia (≥1 mm/h, 31 miembros). No mide convección."
      >
        <span class="ico">🌧</span><span class="lbl">Lluvia</span>
      </button>
      <button
        class="rail-btn"
        class:active={layer === "storm"}
        onclick={() => (layer = "storm")}
        aria-label="Convección: probabilidad de tormenta organizada, no cantidad de lluvia"
        title="Convección — probabilidad de tormenta organizada (CAPE, shear, GOES/GLM). No es cantidad de lluvia."
      >
        <span class="ico">⛈</span><span class="lbl">Convec.</span>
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
    </nav>

    <div class="legend-stack">
      <aside class="sat-legend storm-legend" aria-label="Explicación del vector de tormenta">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (stormLegendOpen = !stormLegendOpen)}
          aria-expanded={stormLegendOpen}
        >
          <span class="sat-legend-title">🌩 Tormenta en movimiento</span>
          <span class="sat-legend-sub">vector ETA · no es un aviso</span>
          <span class="sat-chev" aria-hidden="true">{stormLegendOpen ? "▾" : "▸"}</span>
        </button>
        {#if stormLegendOpen}
          <div class="sat-legend-body">
            <p class="sat-note" style="margin-top:0">
              La línea rosada no dibuja la tormenta: muestra hacia dónde se mueve
              un núcleo detectado en una estación.
            </p>
            {#if etaVectors.length}
              {#each etaVectors.slice(0, 2) as v}
                {@const parts = (v.origin_label || "").split(" · ")}
                <div class="storm-vector">
                  <strong>{stationName(parts[0])} · {parts[1] || "tormenta"}</strong>
                  <span>{v.eta_label}</span>
                  <span>Estación de origen: {parts[0]} · fenómeno METAR: {parts[1] || "—"}</span>
                  <span>Fuente del movimiento: {v.motion_source}</span>
                </div>
              {/each}
              {#if etaVectors.length > 2}
                <p class="sat-note">y {etaVectors.length - 2} vector(es) más.</p>
              {/if}
            {:else}
              <p class="sat-note">
                No hay una tormenta con vector activo en este momento. Cuando una
                estación reporte tormenta, aparecerá la línea rosada y acá verás
                su origen y desplazamiento.
              </p>
            {/if}
            <p class="sat-note">
              <strong>+60m</strong> es el plazo de la proyección.
              La velocidad que muestra la etiqueta{#if firstEtaSpeed} ({firstEtaSpeed} km/h){/if}
              es la velocidad de desplazamiento del núcleo, no la velocidad del viento.
              No es una alerta. Si no ves la nube, activá el satélite o mirá la
              capa Convección.
            </p>
            <div class="storm-actions">
              <button
                class="bm-tab"
                type="button"
                disabled={!satAvailable}
                onclick={() => { if (!satVisible) onToggleSatellite(); }}
              >
                Ver satélite
              </button>
              <button class="bm-tab" type="button" onclick={() => (layer = "storm")}>
                Ver convección
              </button>
            </div>
          </div>
        {/if}
      </aside>
      {#if layer === "wind_gust"}
        <aside class="sat-legend wind-legend" aria-label="Leyenda de viento">
          <button
            class="sat-legend-head"
            type="button"
            onclick={() => (windLegendOpen = !windLegendOpen)}
            aria-expanded={windLegendOpen}
          >
            <span class="sat-legend-title">💨 Viento</span>
            <span class="sat-legend-sub">velocidad o probabilidad</span>
            <span class="sat-chev" aria-hidden="true">{windLegendOpen ? "▾" : "▸"}</span>
          </button>
          {#if windLegendOpen}
            <div class="sat-legend-body">
              <div class="bm-tabs" style="margin-bottom:6px;">
                <button
                  class="bm-tab"
                  class:active={windMode === "speed"}
                  type="button"
                  onclick={() => (windMode = "speed")}
                >
                  Velocidad km/h
                </button>
                <button
                  class="bm-tab"
                  class:active={windMode !== "speed"}
                  type="button"
                  onclick={() => (windMode = "prob")}
                >
                  Prob. ≥70%
                </button>
              </div>
              {#if windMode === "speed"}
                <ul class="sat-rows">
                  {#each LAYER_META.wind_speed.cuts as cut}
                    <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                  {/each}
                </ul>
                <p class="sat-note">
                  Ráfaga GFS 0.25° en km/h. No calibrada, no es un aviso.
                </p>
              {:else}
                <ul class="sat-rows">
                  {#each LAYER_META.wind_gust.cuts as cut}
                    <li><i class="sw" style={`background:${cut.color}`}></i> {cut.label}</li>
                  {/each}
                </ul>
                <p class="sat-note">
                  Probabilidad de ráfaga ≥70 km/h. Los porcentajes no son km/h.
                </p>
              {/if}
            </div>
          {/if}
        </aside>
      {/if}
    {#if layer === "flash_flood"}
      <aside class="sat-legend raudal-legend" aria-label="Leyenda del piloto de raudal">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (raudalLegendOpen = !raudalLegendOpen)}
          aria-expanded={raudalLegendOpen}
        >
          <span class="sat-legend-title">🌊 Raudal calle</span>
          <span class="sat-legend-sub">piloto Mburicaó · diagnóstico</span>
          <span class="sat-chev" aria-hidden="true">{raudalLegendOpen ? "▾" : "▸"}</span>
        </button>
        {#if raudalLegendOpen}
          <div class="sat-legend-body">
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
            <p class="sat-note">
              Las <strong>líneas</strong> son calles y su color es el riesgo calculado.
              Los <strong>puntos</strong> son lugares de referencia, no niveles de riesgo.
              Diagnóstico 1D, no calibrado; azul tenue = sin señal, no es agua ni aviso.
              Pasá el cursor sobre calles y puntos para ver qué son.
            </p>
          </div>
        {/if}
      </aside>
    {/if}
    {#if satVisible}
      <aside class="sat-legend" aria-label="Leyenda del satélite GOES-19">
        <button
          class="sat-legend-head"
          type="button"
          onclick={() => (satLegendOpen = !satLegendOpen)}
          aria-expanded={satLegendOpen}
        >
          <span class="sat-legend-title">🛰 IR GOES-19</span>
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
  {/if}
</div>
