<script>
  let {
    hydroGauge = null,
    aedesDept = null,
    hydroDayOffset = 0,
    onClose = () => {},
  } = $props();

  const STATUS_COLORS = {
    crecida_alta: "#ef4444",
    alerta: "#f97316",
    vigilancia: "#eab308",
    normal: "#22c55e",
    lavado: "#38bdf8",
    eclosion: "#f59e0b",
    baja_presion: "#64748b",
  };

  const STATUS_LABELS = {
    crecida_alta: "Crecida alta",
    alerta: "Alerta",
    vigilancia: "Vigilancia",
    normal: "Normal",
    lavado: "Lavado (lluvia intensa)",
    eclosion: "Ventana de eclosión",
    baja_presion: "Baja presión",
  };

  function svgHydroChart(gauge, activeOffset) {
    const tl = gauge?.timeline || [];
    if (tl.length < 2) return null;
    const W = 310;
    const H = 96;
    const padL = 6;
    const padR = 6;
    const padT = 10;
    const padB = 16;
    const plotW = W - padL - padR;
    const plotH = H - padT - padB;

    const vals = tl.flatMap((t) => [t.discharge_m3s, t.p75_m3s, t.p25_m3s]).filter((v) => Number.isFinite(v));
    const base = Number(gauge.baseline_long_m3s || 0);
    const alertThresh = base > 0 ? base * 1.35 : null;
    if (alertThresh) vals.push(alertThresh);

    const minV = Math.min(...vals) * 0.88;
    const maxV = Math.max(...vals, minV + 1) * 1.06;
    const xAt = (i) => padL + (i / (tl.length - 1)) * plotW;
    const yAt = (v) => padT + (1 - (v - minV) / (maxV - minV)) * plotH;

    const pastPts = [];
    const fcPts = [];
    const bandTop = [];
    const bandBot = [];
    let todayX = null;
    let activePt = null;

    tl.forEach((t, i) => {
      const x = xAt(i);
      const y = yAt(Number(t.discharge_m3s || 0));
      if (t.day_offset === 0) todayX = x;
      if (t.day_offset === activeOffset) activePt = { x, y, val: t.discharge_m3s, date: t.date };
      if (!t.is_forecast) {
        pastPts.push(`${x.toFixed(1)},${y.toFixed(1)}`);
      } else {
        if (fcPts.length === 0 && pastPts.length > 0) fcPts.push(pastPts[pastPts.length - 1]);
        fcPts.push(`${x.toFixed(1)},${y.toFixed(1)}`);
        const yHi = yAt(Number(t.p75_m3s ?? t.discharge_m3s ?? 0));
        const yLo = yAt(Number(t.p25_m3s ?? t.discharge_m3s ?? 0));
        bandTop.push(`${x.toFixed(1)},${yHi.toFixed(1)}`);
        bandBot.unshift(`${x.toFixed(1)},${yLo.toFixed(1)}`);
      }
    });

    const bandPoly = bandTop.length ? [...bandTop, ...bandBot].join(" ") : "";
    const alertY = alertThresh ? yAt(alertThresh) : null;
    return {
      W,
      H,
      padB,
      pastLine: pastPts.join(" "),
      fcLine: fcPts.join(" "),
      bandPoly,
      todayX,
      alertY,
      activePt,
      firstDate: tl[0]?.date?.slice(5) || "-15d",
      lastDate: tl[tl.length - 1]?.date?.slice(5) || "+7d",
    };
  }

  const chart = $derived(hydroGauge ? svgHydroChart(hydroGauge, hydroDayOffset) : null);
</script>

{#if hydroGauge}
  {@const col = STATUS_COLORS[hydroGauge.status] || "#38bdf8"}
  <aside class="ext-card" aria-label="Detalle hidrológico">
    <div class="ext-head">
      <div>
        <strong>🌊 {hydroGauge.name}</strong>
        <span class="ext-sub">{hydroGauge.river}</span>
      </div>
      <div class="ext-head-right">
        <span class="ext-pill" style={`border-color:${col};color:${col}`}>
          {STATUS_LABELS[hydroGauge.status] || hydroGauge.status}
        </span>
        <button type="button" class="ext-close" onclick={onClose} aria-label="Cerrar detalle">✕</button>
      </div>
    </div>

    <p class="ext-summary">{hydroGauge.human_summary}</p>

    {#if chart}
      <svg viewBox={`0 0 ${chart.W} ${chart.H}`} class="ext-svg" role="img" aria-label="Hidrograma -15 a +7 días">
        {#if chart.bandPoly}
          <polygon points={chart.bandPoly} fill={col} opacity="0.18" />
        {/if}
        {#if chart.alertY !== null}
          <line x1="6" y1={chart.alertY} x2={chart.W - 6} y2={chart.alertY} stroke="#f97316" stroke-width="1" stroke-dasharray="3 3" opacity="0.65" />
        {/if}
        {#if chart.todayX !== null}
          <line x1={chart.todayX} y1="6" x2={chart.todayX} y2={chart.H - chart.padB} stroke="#94a3b8" stroke-width="1" stroke-dasharray="2 2" />
          <text x={chart.todayX + 3} y="13" fill="#cbd5e1" font-size="8">Hoy</text>
        {/if}
        {#if chart.pastLine}
          <polyline fill="none" stroke="#38bdf8" stroke-width="2" points={chart.pastLine} />
        {/if}
        {#if chart.fcLine}
          <polyline fill="none" stroke={col} stroke-width="2.2" points={chart.fcLine} />
        {/if}
        {#if chart.activePt}
          <circle cx={chart.activePt.x} cy={chart.activePt.y} r="3.5" fill="#ffffff" stroke={col} stroke-width="2" />
        {/if}
        <text x="6" y={chart.H - 3} fill="#94a3b8" font-size="8">{chart.firstDate} (-15d)</text>
        <text x={chart.W - 56} y={chart.H - 3} fill="#94a3b8" font-size="8">{chart.lastDate} (+7d)</text>
      </svg>
    {/if}

    <div class="ext-meta">
      <span>Pico 7d: <b>{Math.round(Number(hydroGauge.forecast_7d_peak_m3s || 0))} m³/s</b></span>
      <span>Media 90d: <b>{Math.round(Number(hydroGauge.baseline_long_m3s || 0))} m³/s</b></span>
      <span>Banda sombreada: p25–p75</span>
    </div>
  </aside>
{:else if aedesDept}
  {@const r = aedesDept.aedes_risk || {}}
  {@const h7 = aedesDept.horizons?.["7d"] || {}}
  {@const h14 = aedesDept.horizons?.["14d"] || {}}
  {@const col = STATUS_COLORS[r.phase] || "#a855f7"}
  <aside class="ext-card" aria-label="Detalle vector Aedes">
    <div class="ext-head">
      <div>
        <strong>🦟 {aedesDept.department}</strong>
        <span class="ext-sub">Prioridad urbana: {Math.round(Number(r.priority_score || 0) * 100)}%</span>
      </div>
      <div class="ext-head-right">
        <span class="ext-pill" style={`border-color:${col};color:${col}`}>
          {STATUS_LABELS[r.phase] || r.phase}
        </span>
        <button type="button" class="ext-close" onclick={onClose} aria-label="Cerrar detalle">✕</button>
      </div>
    </div>

    <p class="ext-summary">{r.phase_label || "Sin clasificación"}</p>

    <div class="ext-meta">
      <span>Lluvia últimos 7d: <b>{Math.round(Number(r.rain_past_7d_mm || 0))} mm</b></span>
      <span>Lluvia próx. 7d: <b>{Math.round(Number(r.rain_next_7d_mm || 0))} mm</b></span>
      <span>Temp 7d: <b>{Number(h7.t2m_mean_c || 0).toFixed(1)} °C</b></span>
      <span>Lluvia 14d: <b>{Math.round(Number(h14.rain_sum_mm || 0))} mm</b></span>
    </div>
    <p class="ext-caveat">Presión climática del vector ponderada por exposición urbana; no mide casos confirmados de dengue.</p>
  </aside>
{/if}

<style>
  .ext-card {
    position: fixed;
    right: 68px;
    bottom: 156px;
    z-index: 32;
    width: min(350px, calc(100vw - 24px));
    background: rgba(11, 15, 23, 0.96);
    border: 1px solid #334155;
    border-radius: 12px;
    padding: 12px;
    color: #f8fafc;
    box-shadow: 0 14px 34px rgba(0, 0, 0, 0.65);
    backdrop-filter: blur(8px);
  }
  .ext-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 8px;
  }
  .ext-sub {
    display: block;
    font-size: 11px;
    color: #94a3b8;
  }
  .ext-head-right {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .ext-pill {
    font-size: 10px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 99px;
    border: 1px solid;
    white-space: nowrap;
  }
  .ext-close {
    background: transparent;
    border: 1px solid #334155;
    color: #cbd5e1;
    border-radius: 6px;
    width: 24px;
    height: 24px;
    cursor: pointer;
  }
  .ext-summary {
    margin: 8px 0 6px;
    font-size: 12px;
    line-height: 1.35;
    color: #e2e8f0;
  }
  .ext-svg {
    width: 100%;
    height: auto;
    background: #080d16;
    border: 1px solid #1e293b;
    border-radius: 8px;
    margin-bottom: 6px;
  }
  .ext-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 12px;
    font-size: 11px;
    color: #cbd5e1;
  }
  .ext-caveat {
    margin: 6px 0 0;
    font-size: 10px;
    color: #94a3b8;
  }
</style>
