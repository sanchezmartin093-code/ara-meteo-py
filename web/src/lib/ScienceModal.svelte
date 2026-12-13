<script>
  import { PY_DEPARTMENTS } from "./departments.js";
  import { getBestGridForPoint, sampleGridValue } from "./geo.js";
  import { STATIC_MODE } from "./mode.js";

  let {
    open = false,
    mvpData = null,
    onClose = () => {},
  } = $props();

  let lang = $state("es"); // "es" | "gn"
  let verif = $state(null);

  async function loadVerif() {
    if (STATIC_MODE) return;
    try {
      const res = await fetch("/api/verification");
      if (res.ok) verif = await res.json();
    } catch { /* offline */ }
  }

  $effect(() => {
    if (open) loadVerif();
  });

  const fast3gSummary = $derived.by(() => {
    if (!mvpData) return [];
    return PY_DEPARTMENTS.map((d) => {
      const { grid, frame } = getBestGridForPoint(mvpData, 0, d.lon, d.lat);
      const rain = Math.round(sampleGridValue(frame.rain, grid, d.lon, d.lat) * 100);
      const wind = Math.round(sampleGridValue(frame.wind_gust, grid, d.lon, d.lat) * 100);
      return { name: d.name, rain, wind };
    }).sort((a, b) => Math.max(b.rain, b.wind) - Math.max(a.rain, a.wind));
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
        <p class="bm-sub" style="margin:0.2rem 0;">Modo demo: la verificación en vivo requiere el servidor API.</p>
      {:else if mvpData?.meta?.data_mode === "demo_fallback"}
        <div class="al-demo-warn" role="note">
          ⚠ Datos de demostración: los valores del modo 3G no son operativos hasta que haya GFS live.
        </div>
      {/if}

      {#if verif}
        <div class="verif-grid">
          <div class="hm-cell"><span class="hm-k">Estaciones vivas</span><span class="hm-v" style="color:#38bdf8">{verif.live_stations_count}</span></div>
          <div class="hm-cell"><span class="hm-k">Tormentas TSRA</span><span class="hm-v" style="color:#ef4444">{verif.live_storm_reports}</span></div>
          <div class="hm-cell"><span class="hm-k">Snapshots archivo</span><span class="hm-v" style="color:#22c55e">{verif.archive_entries_recent}</span></div>
          <div class="hm-cell"><span class="hm-k">Reportes ESWD</span><span class="hm-v" style="color:#eab308">{verif.citizen_reports_count}</span></div>
        </div>
        <div class="bm-specs">
          <div class="bm-spec-row">
            <span>Meta POD / FAR:</span>
            <span class="bm-tag" style="border-color:#38bdf8">POD ≥ 0.60 · FAR ≤ 0.40</span>
          </div>
          <div class="bm-spec-row">
            <span>Horizonte estratificado:</span>
            <span class="bm-tag" style="border-color:#eab308">MCS 60m · Wake Low 45m · Celda 30m</span>
          </div>
        </div>
      {/if}

      <section class="fast-3g">
        <div class="al-prev-tag">
          {lang === "gn"
            ? "Modo 3G (Guaraní piloto): Ama ha Yvytu ko'ág̃a"
            : "Modo Texto Rápido (3G / Baja señal) — Ahora (+0h)"}
        </div>
        {#each fast3gSummary as row}
          <div class="fast-3g-row">
            <strong>{row.name}</strong>
            <span>
              {lang === "gn"
                ? `Ama ${row.rain}% · Yvytu hatã ${row.wind}%`
                : `Lluvia ${row.rain}% · Viento ${row.wind}%`}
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
