<script>
  // Floating legend explaining map symbols; rows for inactive layers are dimmed.
  let { open = $bindable(false), hydroVisible = false, satVisible = false, threatVisible = true } = $props();
</script>

<button type="button" class="legend-fab" onclick={() => (open = !open)} aria-expanded={open} aria-label="¿Qué significan los símbolos del mapa?" title="¿Qué significan los símbolos?">?</button>

{#if open}
  <aside class="symbol-legend" aria-label="Leyenda de símbolos del mapa">
    <h3>Símbolos del mapa <button type="button" onclick={() => (open = false)} aria-label="Cerrar leyenda">×</button></h3>
    <ul>
      <li><span class="sym pin"></span><span>Lugar que consultaste. Tocá el mapa para ver su pronóstico.</span></li>
      <li class:dim={!threatVisible}><span class="sym storm"></span><span>Tormenta en movimiento: hacia dónde va el núcleo. No es el viento.</span></li>
      <li class:dim={!hydroVisible}><span class="sym rhigh"></span><span><b>▲</b> Río en crecida alta o alerta</span></li>
      <li class:dim={!hydroVisible}><span class="sym rmid"></span><span><b>◆</b> Río en vigilancia (nivel intermedio)</span></li>
      <li class:dim={!hydroVisible}><span class="sym rok"></span><span><b>●</b> Río en nivel normal</span></li>
      <li class:dim={!satVisible}><span class="sym bolt"></span><span>Rayo detectado por satélite (últimos 2 min)</span></li>
      <li><span class="sym active"></span><span>Anillo azul en un botón: capa activa</span></li>
    </ul>
  </aside>
{/if}
