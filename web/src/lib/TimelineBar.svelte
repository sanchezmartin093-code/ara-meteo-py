<script>
  import { LAYER_META, formatAsuncionHour } from "./geo.js";

  let {
    mvpData = null,
    layer = "rain",
    forecastHours = [],
    hourIdx = $bindable(0),
    isPlaying = false,
    dataBadge = "",
    onTogglePlay = () => {},
  } = $props();

  let legendHelpOpen = $state(false);
</script>

<footer class="timeline-dock">
  <div class="dock-row">
    <button class="play-fab" onclick={onTogglePlay} aria-label="Reproducir animación">
      {isPlaying ? "⏸" : "▶"}
    </button>
    <div class="slider-wrap">
      <div class="slider-meta">
        <strong>
          +{forecastHours[hourIdx] ?? 0}h · {formatAsuncionHour(mvpData?.meta?.generated_utc, forecastHours[hourIdx] ?? 0)} PY
        </strong>
        <span>{LAYER_META[layer].full}</span>
        <small class="slider-sub">
          {dataBadge} · generado {formatAsuncionHour(mvpData?.meta?.generated_utc, 0)} PY
        </small>
      </div>
      <input type="range" min="0" max={forecastHours.length - 1} step="1" bind:value={hourIdx} aria-label="Hora del pronóstico" />
      <div class="ticks">
        {#each forecastHours as h}
          <span>+{h}h</span>
        {/each}
      </div>
    </div>
  </div>
  <div class="legend-strip" style="flex-wrap:wrap;gap:6px;align-items:center;">
    {#each LAYER_META[layer].cuts as cut}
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
  </div>
  {#if legendHelpOpen}
    <div style="margin-top:6px;padding:8px 10px;border-radius:10px;background:rgba(15,23,42,0.94);border:1px solid var(--border);display:grid;gap:4px;font-size:11px;color:#cbd5e1;">
      <div class="legend-help-head">
        <strong style="color:#f8fafc;">{LAYER_META[layer].full}</strong>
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
      {#each LAYER_META[layer].cuts as cut}
        <div style="display:flex;align-items:flex-start;gap:6px;">
          <i style="width:8px;height:8px;border-radius:50%;background:{cut.color};display:inline-block;margin-top:4px;flex-shrink:0;"></i>
          <span><strong style="color:#f8fafc;">{cut.label}:</strong> {cut.meaning}</span>
        </div>
      {/each}
    </div>
  {/if}
</footer>
