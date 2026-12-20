<script>
  import { onMount, onDestroy } from "svelte";
  import {
    LAYER_META,
    classifyWatchWarning,
    compassDirection,
    decodeFrameBinary,
    effectiveForecastBaseUtc,
    getBestGridForPoint,
    getRenderGridForDomain,
    isNumericArray,
    formatAsuncionDateTime,
    formatAsuncionTime,
    formatUtcCycle,
    haversineKm,
    nearbyReports,
    nearestStation,
    severityColor,
    sampleGridValue,
    samplePhysicalValue,
    samplePhysicalValueOptional,
  } from "./lib/geo.js";
  import DataStateNote from "./lib/DataStateNote.svelte";
  import Icon from "./lib/Icon.svelte";
  import TimelineBar from "./lib/TimelineBar.svelte";
  import LocationSearch from "./lib/LocationSearch.svelte";
  import LayerDrawer from "./lib/LayerDrawer.svelte";
  import MapCanvas from "./lib/MapCanvas.svelte";
  import AssistantWidget from "./lib/AssistantWidget.svelte";
  import SymbolLegend from "./lib/SymbolLegend.svelte";
  import ExtendedInspectCard from "./lib/ExtendedInspectCard.svelte";
  import { PY_DEPARTMENTS, PY_DISTRICTS } from "./lib/departments.js";
  import {
    activePlace,
    listPlaces,
    migrateLegacyPlaces,
    nearestDepartment,
    savePlace,
  } from "./lib/savedPlaces.js";
  import { STATIC_MODE } from "./lib/mode.js";
  import { formatSatFrameMeta } from "./lib/satTime.js";
  import { readViewState, writeViewState } from "./lib/urlState.js";
  import {
    buildRaudalTrail,
    loadRaudalTrail,
    normalizeReportsPayload,
    saveRaudalTrail,
    stationObservedMs,
    trailToFeatures,
  } from "./lib/raudalTrail.js";

  let playTimer = null;
  let reportsTimer = null;
  let stationsTimer = null;
  let nowcastTimer = null;
  let nwpTimer = null;
  let followTimer = null;
  let trailTimer = null;
  let recentReports = $state([]);
  let raudalTrail = $state(loadRaudalTrail());
  let senPoints = $state([]);

  // Svelte 5 Runes reactive state
  let mvpData = $state(null);
  let fullData = $state(null);
  let sources = $state([]);
  let liveSnapshot = $state(null);
  let domain = $state(readViewState().domain ?? "focus_py");
  let layer = $state("threat");
  let hourIdx = $state(0);
  let followNow = $state(true);
  let nowTick = $state(Date.now());
  let dataFetchedAt = $state(Date.now());
  let isPlaying = $state(false);
  let particlesEnabled = $state(true);
  function initialStationsVisible() {
    try {
      return localStorage.getItem("ara_stations_visible") !== "0";
    } catch {
      return true;
    }
  }
  let stationsVisible = $state(initialStationsVisible());
  let reportsVisible = $state(true);
  let aedesVisible = $state(false);
  let hydroVisible = $state(false);
  let hydroDayOffset = $state(0);
  let hydroPlaying = $state(false);
  let hydroTimer = null;
  let selectedHydroGauge = $state(null);
  let selectedAedesDept = $state(null);
  let weathernextData = $state(null);
  let hydroData = $state(null);

  $effect(() => {
    if (typeof document === "undefined") return;
    document.body.classList.toggle("assistant-open", assistantOpen);
    return () => document.body.classList.remove("assistant-open");
  });

  function toggleHydroPlay() {
    hydroPlaying = !hydroPlaying;
    if (hydroTimer) {
      clearInterval(hydroTimer);
      hydroTimer = null;
    }
    if (hydroPlaying) {
      hydroTimer = setInterval(() => {
        hydroDayOffset = hydroDayOffset >= 6 ? -15 : hydroDayOffset + 1;
      }, 650);
    }
  }

  $effect(() => {
    if (!hydroVisible) {
      if (hydroTimer) {
        clearInterval(hydroTimer);
        hydroTimer = null;
      }
      hydroPlaying = false;
      selectedHydroGauge = null;
    }
  });

  $effect(() => {
    if (!aedesVisible) selectedAedesDept = null;
  });
  let places = $state([]);
  let activeSaved = $state(null);
  let saveStatus = $state("");
  let satVisible = $state(false);
  let satIrAvailable = $state(false);
  let satIrVersion = $state("");
  let satGlmAvailable = $state(false);
  let satAvailable = $derived(satIrAvailable || satGlmAvailable);
  let satFrames = $state([]);
  let satFrameIdx = $state(-1);
  let satPlaying = $state(false);
  let satSpeedMs = $state(450);
  let satOpacity = $state(1.0);
  let satCadenceMin = $state(30);
  let satPlayTimer = null;
  let goesMotion = $state(null);
  let satPreloaded = new Set();
  let satMeta = $derived(
    formatSatFrameMeta(satFrames, satFrameIdx, satIrVersion, Date.now(), satCadenceMin)
  );
  let satIsLatest = $derived(satMeta.isLatest);
  let satFrameUrl = $derived.by(() => {
    if (!satFrames.length) return "";
    const idx = satFrameIdx >= 0 && satFrameIdx < satFrames.length ? satFrameIdx : satFrames.length - 1;
    return satFrames[idx]?.url || "";
  });
  let showFullField = $state(false);
  let glmMeta = $state(null);
  let pickedPoint = $state(null); // { lon, lat, label, station }
  let hoverProbe = $state(null); // { lon, lat }
  const hoverReadout = $derived.by(() => {
    if (!hoverProbe || !mvpData) return null;
    const { lon, lat } = hoverProbe;
    const { grid, frame } = getBestGridForPoint(mvpData, activeHour, lon, lat);
    if (!frame || !grid) return null;
    const rainPct = Math.round(sampleGridValue(frame.rain, grid, lon, lat) * 100);
    const windPct = Math.round(sampleGridValue(frame.wind_gust, grid, lon, lat) * 100);
    const stormPct = Math.round(sampleGridValue(frame.storm, grid, lon, lat) * 100);
    const raudalPct = Math.round(sampleGridValue(frame.flash_flood, grid, lon, lat) * 100);
    const hailPct = isNumericArray(frame.hail_proxy)
      ? Math.round(sampleGridValue(frame.hail_proxy, grid, lon, lat) * 100)
      : 0;
    const peak = Math.max(rainPct, windPct, stormPct, raudalPct, hailPct);
    const rainMmh = samplePhysicalValue(frame.rain_mmh, grid, lon, lat);
    const gustKmh = samplePhysicalValue(frame.gust_kmh, grid, lon, lat);
    const cape = samplePhysicalValue(frame.cape_jkg, grid, lon, lat);
    let summary = `Amenaza ${peak}%`;
    let levelLabel = peak >= 75 ? "Muy alto" : peak >= 55 ? "Alto" : peak >= 30 ? "Moderado" : "Bajo";
    let driver = "";
    let metaKey = layer;
    let cutIdx = peak >= 75 ? 3 : peak >= 55 ? 2 : peak >= 30 ? 1 : 0;
    if (layer === "threat") {
      const candidates = [
        ["Tormenta", stormPct],
        ["Lluvia", rainPct],
        ["Viento", windPct],
        ["Granizo*", hailPct],
        ["Raudal", raudalPct],
      ].sort((a, b) => b[1] - a[1]);
      if (candidates[0][1] >= 10) driver = `Causa principal: ${candidates[0][0]} ${candidates[0][1]}%`;
    } else if (layer === "rain") {
      if (rainMode === "rate") {
        summary = `Lluvia ${rainMmh.toFixed(1)} mm/h`;
        metaKey = "rain_rate";
        cutIdx = rainMmh >= 50 ? 4 : rainMmh >= 25 ? 3 : rainMmh >= 10 ? 2 : rainMmh >= 2 ? 1 : 0;
      } else {
        summary = `Lluvia ≥15mm/h: ${rainPct}%`;
        cutIdx = rainPct >= 75 ? 3 : rainPct >= 55 ? 2 : rainPct >= 30 ? 1 : 0;
      }
      levelLabel = LAYER_META[metaKey]?.cuts?.[cutIdx]?.label || levelLabel;
    } else if (layer === "wind_gust") {
      if (windMode === "speed") {
        summary = `Ráfaga ${Math.round(gustKmh)} km/h`;
        metaKey = "wind_speed";
        cutIdx = gustKmh >= 80 ? 4 : gustKmh >= 60 ? 3 : gustKmh >= 40 ? 2 : gustKmh >= 20 ? 1 : 0;
      } else {
        summary = `Viento ≥70km/h: ${windPct}%`;
        cutIdx = windPct >= 75 ? 3 : windPct >= 55 ? 2 : windPct >= 30 ? 1 : 0;
      }
      levelLabel = LAYER_META[metaKey]?.cuts?.[cutIdx]?.label || levelLabel;
    } else if (layer === "storm") {
      if (stormMode === "cape") {
        summary = `CAPE ${Math.round(cape)} J/kg`;
        metaKey = "storm_cape";
        cutIdx = cape >= 4500 ? 4 : cape >= 3000 ? 3 : cape >= 1500 ? 2 : cape >= 500 ? 1 : 0;
      } else {
        summary = `Tormenta ${stormPct}%`;
        cutIdx = stormPct >= 75 ? 3 : stormPct >= 55 ? 2 : stormPct >= 30 ? 1 : 0;
      }
      levelLabel = LAYER_META[metaKey]?.cuts?.[cutIdx]?.label || levelLabel;
    } else if (layer === "hail_proxy") {
      summary = `Granizo* ${hailPct}%`;
      cutIdx = hailPct >= 75 ? 3 : hailPct >= 55 ? 2 : hailPct >= 30 ? 1 : 0;
      levelLabel = LAYER_META[metaKey]?.cuts?.[cutIdx]?.label || levelLabel;
    } else if (layer === "flash_flood") {
      summary = `Raudal ${raudalPct}%`;
      cutIdx = raudalPct >= 75 ? 3 : raudalPct >= 55 ? 2 : raudalPct >= 30 ? 1 : 0;
      levelLabel = LAYER_META[metaKey]?.cuts?.[cutIdx]?.label || levelLabel;
    }
    const activeCut = LAYER_META[metaKey]?.cuts?.[cutIdx];
    const meaning = activeCut?.meaning || "";
    const cutColor = activeCut?.color || severityColor(peak / 100);
    const activeArea =
      (layer === "threat" && peak >= 30) ||
      (layer === "rain" && (rainMode === "rate" ? rainMmh >= 2 : rainPct >= 30)) ||
      (layer === "wind_gust" && (windMode === "speed" ? gustKmh >= 40 : windPct >= 30)) ||
      (layer === "storm" && (stormMode === "cape" ? cape >= 500 : stormPct >= 30)) ||
      (layer === "hail_proxy" && hailPct >= 30) ||
      (layer === "flash_flood" && raudalPct >= 30);
    let sourceLabel = "";
    let validLabel = "";
    if (layer === "flash_flood") {
      const stations = liveSnapshot?.stations?.length
        ? liveSnapshot.stations
        : (mvpData?.stations ?? []);
      const near = nearestStation(stations, lon, lat, 40);
      const st = near?.station;
      const observedMs = stationObservedMs(st);
      const obsFresh =
        st &&
        (st.severity === "storm" || st.severity === "rain") &&
        Number(st.precip_mm) >= 5 &&
        (observedMs == null || nowTick - observedMs <= 90 * 60 * 1000);
      sourceLabel = raudalPct >= 30 ? (obsFresh ? "Observado" : "Pronóstico") : "";
      validLabel = formatAsuncionTime(
        effectiveForecastBaseUtc(mvpData?.meta, nowTick),
        activeHour
      );
    }
    return {
      coords: `${lat.toFixed(2)}°, ${lon.toFixed(2)}°`,
      summary,
      levelLabel,
      meaning,
      driver,
      activeArea,
      x: hoverProbe.x ?? null,
      y: hoverProbe.y ?? null,
      color: cutColor,
      sourceLabel,
      validLabel,
    };
  });

  const RAUDAL_METRO_PLACES = [
    { id: "asu", label: "Asunción", lon: -57.635, lat: -25.282 },
    { id: "luque", label: "Luque", lon: -57.487, lat: -25.266 },
    { id: "sl", label: "San Lorenzo", lon: -57.509, lat: -25.34 },
    { id: "lambare", label: "Lambaré", lon: -57.624, lat: -25.344 },
    { id: "fdm", label: "F. de la Mora", lon: -57.551, lat: -25.318 },
    { id: "nemby", label: "Ñemby", lon: -57.535, lat: -25.394 },
    { id: "ve", label: "Villa Elisa", lon: -57.593, lat: -25.367 },
    { id: "mra", label: "M. R. Alonso", lon: -57.532, lat: -25.209 },
    { id: "capiata", label: "Capiatá", lon: -57.445, lat: -25.355 },
    { id: "itaugua", label: "Itauguá", lon: -57.354, lat: -25.388 },
  ];

  function focusRaudalPlace(place) {
    if (domain !== "focus_py") domain = "focus_py";
    flyTo(place.lon, place.lat, 11.2);
  }

  function syncRaudalTrail() {
    const stations = liveSnapshot?.stations?.length
      ? liveSnapshot.stations
      : (mvpData?.stations ?? []);
    const next = buildRaudalTrail({
      stations,
      reports: recentReports,
      previous: raudalTrail,
      nowMs: Date.now(),
    });
    raudalTrail = next;
    saveRaudalTrail(next);
  }

  const raudalTrailFeatures = $derived(trailToFeatures(raudalTrail));
  const raudalTrailCount = $derived(raudalTrail.length);
  const raudalUpdatedLabel = $derived.by(() => {
    if (!dataFetchedAt) return "—";
    return formatAsuncionTime(new Date(dataFetchedAt).toISOString(), 0);
  });
  const raudalReportsRecent = $derived.by(() => {
    const now = nowTick || Date.now();
    return recentReports
      .filter((r) => r && r.hazard === "raudal")
      .map((r) => {
        const ts = Date.parse(
          String(r.timestamp_utc || "").replace(/([+-]\d{2})(\d{2})$/, "$1:$2")
        );
        const ageMin = Number.isFinite(ts) ? Math.max(0, Math.round((now - ts) / 60000)) : null;
        return { ...r, ageMin };
      })
      .filter((r) => r.ageMin == null || r.ageMin <= 180)
      .sort((a, b) => (a.ageMin ?? 9999) - (b.ageMin ?? 9999))
      .slice(0, 3);
  });
  let sheetOpen = $state(false);
  let fabMenuOpen = $state(false);
  let legendOpen = $state(false);
  let assistantOpen = $state(false);
  let bulletinOpen = $state(false);
  let alertsOpen = $state(false);
  let reportOpen = $state(false);
  let reportInitialHazard = $state(null);
  let scienceOpen = $state(false);
  let nowcastOpen = $state(false);
  let nowcastDet = $state(null);
  let nowcastEns = $state(null);
  let nowcastLoaded = $state(false);
  let nowcastLoading = $state(false);
  let nowcastStatus = $state("idle");
  let refreshing = $state(false);
  let minuteMode = $state(false);
  let minuteIdx = $state(0);
  let raudalPointsVisible = $state(false);
  let windMode = $state("speed");
  let rainMode = $state("rate");
  let stormMode = $state("cape");
  let raudalMode = $state("risk");
  // Unified technical view with citizen-first summary card.
  let offline = $state(typeof navigator !== "undefined" ? !navigator.onLine : false);
  function initialDecisionOpen() {
    try {
      const collapsed = localStorage.getItem("ara_decision_collapsed");
      if (collapsed !== null) return collapsed !== "1";
      // Migrate the old dismiss flag: dismissed users now keep a compact,
      // always-available summary pill instead of losing the card forever.
      return localStorage.getItem("ara_decision_closed") !== "1";
    } catch {
      return true;
    }
  }
  let decisionOpen = $state(initialDecisionOpen());

  let layersOpen = $state(false);
  let drawerOpen = $state(false);
  let weatherExplainOpen = $state(true);
  let infoMenuOpen = $state(true);

  let drawerScope = $state("NAT");
  let searchQuery = $state("");
  let searchExpanded = $state(false);
  function tutorialFirstVisit() {
    try {
      return localStorage.getItem("ara_tutorial_done") !== "1";
    } catch {
      return true;
    }
  }
  let tutorialOpen = $state(tutorialFirstVisit());
  let mapHintOpen = $state(
    typeof localStorage !== "undefined" ? localStorage.getItem("ara_map_hint_done") !== "1" : false
  );
  function dismissMapHint() {
    mapHintOpen = false;
    try {
      localStorage.setItem("ara_map_hint_done", "1");
    } catch {
      /* private mode */
    }
  }
  let slowBoot = $state(false);
  let slowBootTimer = null;
  let meteogramTab = $state("threat");
  function dismissTutorial() {
    tutorialOpen = false;
    try {
      localStorage.setItem("ara_tutorial_done", "1");
    } catch {
      /* private mode */
    }
  }
  let remoteHits = $state([]);
  let locating = $state(false);
  let geoError = $state("");
  let shareStatus = $state("idle"); // "idle" | "copied" | "error"
  let shareTimer = null;

  // A shared link is read once, before the first effect can rewrite the URL,
  // and applied after the hourly payload loads (see applySharedView). The
  // camera and any picked point are never serialized.
  const sharedView = readViewState();
  let pointSeriesData = $state(null);
  let pointSeriesKey = "";
  const frameRequests = new Map();
  let legacyFullPromise = null;
  let fullDataLoading = false;
  let legacyFallbackAttempted = false;
  let legacyFallbackPromise = null;
  let frameStamp = 0;
  let activeFrameLoadTimer = null;
  let prefetchTimer = null;
  let urlSyncTimer = null;
  let loadGeneration = 0;

  function collapseDecision() {
    decisionOpen = false;
    try {
      localStorage.setItem("ara_decision_collapsed", "1");
      localStorage.removeItem("ara_decision_closed");
    } catch {
      /* private mode */
    }
  }
  function expandDecision() {
    decisionOpen = true;
    try {
      localStorage.setItem("ara_decision_collapsed", "0");
      localStorage.removeItem("ara_decision_closed");
    } catch {
      /* private mode */
    }
  }

  // Camera command for MapCanvas. Every flyTo replaces the object so the
  // component can react to the monotonically increasing tick.
  let mapView = $state({ lon: -57.6, lat: -24.5, zoom: 4.9, tick: 0 });
  function flyTo(lon, lat, zoom) {
    mapView = { lon, lat, zoom, tick: mapView.tick + 1 };
  }

  const forecastHours = $derived(
    mvpData ? mvpData.meta.forecast_hours : Array.from({ length: 25 }, (_, i) => i)
  );
  const activeHour = $derived(forecastHours[hourIdx] ?? 0);

  const activeSavedDept = $derived.by(() => {
    if (!activeSaved) return null;
    return PY_DEPARTMENTS.find((d) => d.id === activeSaved.deptId) || null;
  });

  // HUD pill: one number, one color, no map reading required.
  const hudThreat = $derived.by(() => {
    if (!mvpData || !activeSavedDept) {
      return { pct: 0, color: "#64748b", label: "sin datos" };
    }
    const { grid, frame } = getBestGridForPoint(
      mvpData,
      activeHour,
      activeSavedDept.lon,
      activeSavedDept.lat,
    );
    if (!frame) {
      return { pct: 0, color: "#64748b", label: "cargando" };
    }
    const pct = Math.round(
      Math.max(
        ...["rain", "storm", "wind_gust", "hail_proxy", "flash_flood"].map((key) =>
          sampleGridValue(frame[key], grid, activeSavedDept.lon, activeSavedDept.lat),
        ),
      ) * 100,
    );
    const label =
      pct >= 75 ? "riesgo alto" : pct >= 55 ? "precaución" : pct >= 30 ? "vigilancia" : "sin amenaza";
    return { pct, color: severityColor(pct / 100), label };
  });

  // Sub-mode of the active layer. Layers with a single rendering (threat,
  // hail_proxy) have none; this is what the URL stores as `mode`.
  const activeMode = $derived(
    layer === "rain"
      ? rainMode
      : layer === "storm"
        ? stormMode
        : layer === "wind_gust"
          ? windMode
          : layer === "flash_flood"
            ? raudalMode
            : null
  );

  const nowcastLeads = $derived(
    (nowcastEns?.leads ?? [])
      .slice()
      .sort((a, b) => a.lead_min - b.lead_min)
      .map((lead) => ({ lead_min: lead.lead_min, valid_utc: lead.valid_utc }))
  );
  const activeNowcastLead = $derived.by(() => {
    const leads = (nowcastEns?.leads ?? []).slice().sort((a, b) => a.lead_min - b.lead_min);
    return leads[Math.min(minuteIdx, Math.max(0, leads.length - 1))] ?? null;
  });
  // The nowcast field feeds the street-level raudal kernel at all times.
  // The map raster only switches to it in minute mode (nowcastOverlay).
  const nowcastField = $derived.by(() => {
    if (!nowcastEns?.target_grid || !activeNowcastLead?.p_cold_cloud) return null;
    return {
      grid: nowcastEns.target_grid,
      values: activeNowcastLead.p_cold_cloud.map((value) =>
        value == null ? 0 : Math.round(value * 100)
      ),
    };
  });
  const windSpeedMode = $derived(layer === "wind_gust" && windMode === "speed");
  const spectrumMode = $derived(
    windSpeedMode ||
      (layer === "rain" && rainMode === "rate") ||
      (layer === "storm" && stormMode === "cape") ||
      (layer === "flash_flood" && raudalMode === "depth")
  );
  const nowcastOverlay = $derived(minuteMode && !spectrumMode ? nowcastField : null);
  const nowcastPoint = $derived(
    pickedPoint
      ? { lon: pickedPoint.lon, lat: pickedPoint.lat, label: pickedPoint.label }
      : { lon: -57.635, lat: -25.282, label: "Asunción" }
  );
  const nowcastAtPoint = $derived.by(() => {
    const grid = nowcastEns?.target_grid;
    if (!grid) return [];
    return (nowcastEns?.leads ?? [])
      .slice()
      .sort((a, b) => a.lead_min - b.lead_min)
      .map((lead) => ({
        lead: lead.lead_min,
        pCold: samplePhysicalValueOptional(
          lead.p_cold_cloud,
          grid,
          nowcastPoint.lon,
          nowcastPoint.lat
        ),
        p50: samplePhysicalValueOptional(lead.bt_p50_c, grid, nowcastPoint.lon, nowcastPoint.lat),
      }));
  });

  // Raudal is a metropolitan street-scale risk layer: when selected on the
  // national intake view, zoom into Asunción + Gran Asunción so block and
  // street detail is visible instead of the country overview. User camera
  // moves are not written back to mapView, so this only runs on selection or
  // on initial load of a shared raudal URL.
  $effect(() => {
    if (layer === "flash_flood" && domain === "focus_py" && mapView.zoom < 8.4) {
      flyTo(-57.575, -25.315, 9.2);
    }
  });

  // Hourly layer/domain changes leave minute mode; the minute raster is its
  // own probability field, not an hourly hazard layer.
  $effect(() => {
    void layer;
    void domain;
    minuteMode = false;
  });
  $effect(() => {
    if (spectrumMode) minuteMode = false;
  });

  // Mirror the current view selection into the query string so the picture is
  // shareable. Only layer, its sub-mode, domain and the forecast lead are
  // written; the camera and the picked point stay local.
  $effect(() => {
    // While auto-follow owns the clock, omit `h` so a reload keeps following.
    // A scrubbed/manual hour is explicit and is shared as `h`. Debounce the
    // history.replaceState call so dragging the slider stays at 60 fps.
    const state = { layer, mode: activeMode, domain, h: followNow ? null : activeHour };
    if (urlSyncTimer) clearTimeout(urlSyncTimer);
    urlSyncTimer = setTimeout(() => {
      urlSyncTimer = null;
      writeViewState(state);
    }, 140);
  });

  async function loadClimateHydroOverlays() {
    if (STATIC_MODE) return;
    try {
      const capRes = await fetch("/api/capabilities");
      const cap = capRes.ok ? await capRes.json() : null;
      const wantWn = cap ? Boolean(cap?.nowcast?.weathernext) : false;
      const wantHydro = cap ? Boolean(cap?.hydro?.flood_gauges) : false;
      const [wnRes, hyRes] = await Promise.allSettled([
        wantWn ? fetch("/api/nowcast/weathernext") : Promise.resolve(null),
        wantHydro ? fetch("/api/hydro/gauges") : Promise.resolve(null),
      ]);
      if (wnRes.status === "fulfilled" && wnRes.value?.ok) {
        weathernextData = await wnRes.value.json();
      }
      if (hyRes.status === "fulfilled" && hyRes.value?.ok) {
        hydroData = await hyRes.value.json();
      }
    } catch {
      /* ignore */
    }
  }

  async function loadNowcast() {
    if (STATIC_MODE || nowcastLoading) return;
    nowcastLoading = true;
    nowcastStatus = "loading";
    try {
      // The nowcast artifacts come from offline pipelines and are often absent.
      // Ask the server first so the browser does not log a 404 every 10 min.
      let capabilities = null;
      try {
        const capRes = await fetch("/api/capabilities");
        if (capRes.ok) capabilities = await capRes.json();
      } catch {
        /* fall back to probing both artifacts */
      }
      const wantDet = capabilities ? Boolean(capabilities?.nowcast?.deterministic) : true;
      const wantEns = capabilities ? Boolean(capabilities?.nowcast?.ensemble) : true;
      const wantWn = capabilities ? Boolean(capabilities?.nowcast?.weathernext) : false;
      const wantHydro = capabilities ? Boolean(capabilities?.hydro?.flood_gauges) : false;

      const [detResult, ensResult, wnResult, hydroResult] = await Promise.allSettled([
        wantDet ? fetch("/api/nowcast/deterministic") : Promise.resolve(null),
        wantEns ? fetch("/api/nowcast/ensemble") : Promise.resolve(null),
        wantWn ? fetch("/api/nowcast/weathernext") : Promise.resolve(null),
        wantHydro ? fetch("/api/hydro/gauges") : Promise.resolve(null),
      ]);
      if (!wantDet) nowcastDet = null;
      if (!wantEns) nowcastEns = null;
      if (wnResult.status === "fulfilled" && wnResult.value?.ok) {
        try {
          weathernextData = await wnResult.value.json();
        } catch {
          /* ignore */
        }
      }
      if (hydroResult.status === "fulfilled" && hydroResult.value?.ok) {
        try {
          hydroData = await hydroResult.value.json();
        } catch {
          /* ignore */
        }
      }
      if (detResult.status === "fulfilled" && detResult.value?.ok) {
        try {
          nowcastDet = await detResult.value.json();
        } catch {
          /* pending */
        }
      }
      if (ensResult.status === "fulfilled" && ensResult.value?.ok) {
        try {
          nowcastEns = await ensResult.value.json();
        } catch {
          /* pending */
        }
      }
      nowcastStatus = nowcastEns?.leads?.length ? "ready" : "pending";
    } finally {
      nowcastLoaded = true;
      nowcastLoading = false;
    }
  }

  function compactSkeleton(payload) {
    return {
      meta: payload.meta,
      stations: payload.stations || [],
      eta_vectors: payload.eta_vectors || [],
      lead_summaries: payload.lead_summaries || {},
      frames: {},
      py_frames: {},
    };
  }

  function hasAllFrames(data) {
    if (!data?.meta) return false;
    const hours = data.meta.forecast_hours || [];
    return hours.length > 0 && hours.every((h) => data.frames?.[String(h)] && data.py_frames?.[String(h)]);
  }

  function metaSignature(data) {
    const m = data?.meta;
    if (!m) return "";
    return [m.data_mode, m.generated_utc, (m.forecast_hours || []).join(",")].join("|");
  }

  async function fetchLegacySnapshot() {
    const res = await fetch("/api/mvp_hourly.json");
    if (!res.ok) throw new Error(`legacy ${res.status}`);
    return res.json();
  }

  async function ensureFullData() {
    if (fullData && hasAllFrames(fullData)) return fullData;
    if (STATIC_MODE) {
      if (mvpData) fullData = mvpData;
      return fullData;
    }
    if (mvpData && hasAllFrames(mvpData)) {
      fullData = mvpData;
      return fullData;
    }
    if (legacyFullPromise) return legacyFullPromise;
    fullDataLoading = true;
    legacyFullPromise = (async () => {
      try {
        const payload = await fetchLegacySnapshot();
        fullData = payload;
        return payload;
      } catch {
        return null;
      } finally {
        fullDataLoading = false;
        legacyFullPromise = null;
      }
    })();
    return legacyFullPromise;
  }

  function installCompactFrame(domainKey, hour, frame) {
    if (!mvpData) return;
    if (!frame._stamp) frame._stamp = ++frameStamp;
    const prop = domainKey === "macro_sa" ? "frames" : "py_frames";
    mvpData = {
      ...mvpData,
      [prop]: { ...(mvpData[prop] || {}), [String(hour)]: frame },
    };
  }

  function loadLegacyFallbackOnce() {
    if (legacyFallbackAttempted) return legacyFallbackPromise || Promise.resolve(null);
    legacyFallbackAttempted = true;
    legacyFallbackPromise = (async () => {
      try {
        const legacy = await fetchLegacySnapshot();
        fullData = legacy;
        mvpData = legacy;
        hourIdx = closestLeadIndex(legacy);
        return legacy;
      } catch {
        return null;
      } finally {
        legacyFallbackPromise = null;
      }
    })();
    return legacyFallbackPromise;
  }

  async function ensureCompactFrame(domainKey, hour, force = false, lowPriority = false) {
    if (!mvpData || STATIC_MODE) return;
    const prop = domainKey === "macro_sa" ? "frames" : "py_frames";
    if (!force && mvpData[prop]?.[String(hour)]) return;
    const key = `${domainKey}:${hour}`;
    if (!force && frameRequests.has(key)) return frameRequests.get(key);
    const meta = mvpData.meta;
    const grid = domainKey === "macro_sa" ? meta.grid : meta.py_grid;
    const generation = loadGeneration;
    const p = (async () => {
      try {
        const init = { cache: "default" };
        // `priority` is supported by Chromium and ignored by older engines.
        if (lowPriority) init.priority = "low";
        const res = await fetch(`/api/mvp_hourly/frame/${hour}?domain=${domainKey}`, init);
        if (!res.ok) throw new Error(`frame ${res.status}`);
        const buf = await res.arrayBuffer();
        if (generation !== loadGeneration) return;
        const frame = decodeFrameBinary(buf, grid);
        if (!frame) throw new Error("decode");
        installCompactFrame(domainKey, hour, frame);
      } catch {
        if (generation !== loadGeneration) return;
        // Compact endpoints unavailable (older API or static demo proxy): fall
        // back once to the legacy full snapshot so the map remains usable.
        await loadLegacyFallbackOnce();
      } finally {
        if (frameRequests.get(key) === p) frameRequests.delete(key);
      }
    })();
    frameRequests.set(key, p);
    return p;
  }

  function connectionAllowsPrefetch() {
    if (typeof navigator === "undefined") return true;
    const conn = navigator.connection;
    if (conn?.saveData) return false;
    if (conn?.effectiveType && /(^|-)2g$|3g$/.test(String(conn.effectiveType))) return false;
    return true;
  }

  function scheduleIdle(callback, delay = 350) {
    if (typeof window === "undefined") return null;
    let cancelled = false;
    let timerId = null;
    let idleId = null;
    timerId = setTimeout(() => {
      timerId = null;
      if (cancelled) return;
      if (typeof window.requestIdleCallback === "function") {
        idleId = window.requestIdleCallback(() => {
          idleId = null;
          if (!cancelled) callback();
        }, { timeout: 900 });
      } else {
        callback();
      }
    }, delay);
    return () => {
      cancelled = true;
      if (timerId) clearTimeout(timerId);
      if (idleId != null && typeof window.cancelIdleCallback === "function") {
        window.cancelIdleCallback(idleId);
      }
    };
  }

  const cancelIdleRef = { current: null };
  let prefetchAnchor = null;
  function cancelPrefetch() {
    if (prefetchTimer) {
      clearTimeout(prefetchTimer);
      prefetchTimer = null;
    }
    if (cancelIdleRef.current) {
      cancelIdleRef.current();
      cancelIdleRef.current = null;
    }
    prefetchAnchor = null;
  }

  function scheduleNeighborPrefetch(hour) {
    if (prefetchAnchor === hour && (prefetchTimer || cancelIdleRef.current)) return;
    cancelPrefetch();
    prefetchAnchor = hour;
    if (STATIC_MODE || !mvpData || !connectionAllowsPrefetch()) return;
    const hours = forecastHours;
    const idx = hours.indexOf(hour);
    if (idx < 0) return;
    const neighbors = [];
    if (idx + 1 < hours.length) neighbors.push(hours[idx + 1]);
    if (idx - 1 >= 0) neighbors.push(hours[idx - 1]);
    if (!neighbors.length) return;
    cancelIdleRef.current = scheduleIdle(() => {
      cancelIdleRef.current = null;
      let cancelled = false;
      const generation = loadGeneration;
      const run = async () => {
        for (const h of neighbors) {
          if (cancelled || generation !== loadGeneration || STATIC_MODE || !mvpData) return;
          if (activeHour === h) continue;
          const tasks = [];
          if (!mvpData.py_frames?.[String(h)]) tasks.push(ensureCompactFrame("focus_py", h, false, true));
          if (!mvpData.frames?.[String(h)]) tasks.push(ensureCompactFrame("macro_sa", h, false, true));
          if (tasks.length) await Promise.allSettled(tasks);
        }
      };
      void run();
      cancelIdleRef.current = () => { cancelled = true; };
    }, 400);
  }

  async function loadHourFrames(hour, { force = false } = {}) {
    if (STATIC_MODE || !mvpData) return;
    if (hasAllFrames(mvpData)) return;
    await Promise.allSettled([
      ensureCompactFrame("focus_py", hour, force),
      ensureCompactFrame("macro_sa", hour, force),
    ]);
    if (activeHour === hour) scheduleNeighborPrefetch(hour);
  }

  async function loadPointSeries(lon, lat) {
    if (STATIC_MODE || !mvpData) return;
    const key = `${lon.toFixed(4)},${lat.toFixed(4)}|${mvpData.meta?.generated_utc || ""}`;
    if (pointSeriesKey === key && pointSeriesData) return;
    try {
      const res = await fetch(
        `/api/mvp_hourly/point.json?lon=${lon.toFixed(5)}&lat=${lat.toFixed(5)}`
      );
      if (!res.ok) return;
      const data = await res.json();
      if (Array.isArray(data?.leads) && data.leads.length) {
        pointSeriesKey = key;
        pointSeriesData = data;
      }
    } catch {
      /* local frame fallback remains available */
    }
  }

  // Load both grids for the active hour: the macro South America raster is
  // always the basemap field (even when the selected domain is Paraguay), so
  // the whole continent is coloured and Paraguay is not an isolated square.
  // Coalesce rapid slider input so scrubbing requests only the hour where the
  // user settles instead of every intermediate lead.
  $effect(() => {
    if (!mvpData || STATIC_MODE || hasAllFrames(mvpData)) return;
    const h = activeHour;
    // Passing over an already-loaded hour during a drag must not leave a
    // pending neighbor prefetch behind for a lead the user already swept past.
    if (prefetchAnchor !== null && prefetchAnchor !== h) cancelPrefetch();
    if (activeFrameLoadTimer) {
      clearTimeout(activeFrameLoadTimer);
      activeFrameLoadTimer = null;
    }
    const missing =
      !mvpData.py_frames?.[String(h)] || !mvpData.frames?.[String(h)];
    if (!missing) {
      scheduleNeighborPrefetch(h);
      return;
    }
    activeFrameLoadTimer = setTimeout(() => {
      activeFrameLoadTimer = null;
      void loadHourFrames(h);
    }, 45);
    return () => {
      if (activeFrameLoadTimer) {
        clearTimeout(activeFrameLoadTimer);
        activeFrameLoadTimer = null;
      }
    };
  });

  // Point meteogram is computed server-side (tiny JSON) instead of downloading
  // every grid frame for every hour.
  $effect(() => {
    if (!pickedPoint || !mvpData) return;
    void loadPointSeries(pickedPoint.lon, pickedPoint.lat);
  });

  // Legacy full snapshot is loaded only when a detail modal explicitly needs it.
  $effect(() => {
    if (alertsOpen || bulletinOpen) void ensureFullData();
  });

  // Raudal street kernel reads the short-range nowcast field; load it only when
  // that layer is actually selected.
  $effect(() => {
    if (layer === "flash_flood" && !STATIC_MODE && !nowcastLoaded) {
      void ensureNowcast(false);
    }
  });

  // Unified view keeps technical layers accessible alongside the citizen summary.
  $effect(() => {
    if (typeof document !== "undefined") {
      document.body.classList.remove("citizen-mode", "municipal-mode");
      document.body.classList.add("expert-mode");
    }
  });

  async function refreshMapData(force = false) {
    if (refreshing) return;
    if (typeof force !== "boolean") force = true;
    refreshing = true;
    nowTick = Date.now();
    try {
      if (!STATIC_MODE) {
        const [mvpRes, liveRes, repRes] = await Promise.allSettled([
          fetch("/api/mvp_hourly.meta.json", { cache: "no-cache" }),
          fetch("/api/stations/live", { cache: "no-store" }),
          fetch("/api/reports?format=geojson", { cache: "no-store" }),
        ]);
        let reloaded = false;
        if (mvpRes.status === "fulfilled" && mvpRes.value?.ok) {
          try {
            const metaPayload = await mvpRes.value.json();
            if (metaPayload?.meta) {
              dataFetchedAt = Date.now();
              const oldSig = metaSignature(mvpData);
              const newSig = metaSignature(metaPayload);
              if (force || !mvpData || oldSig !== newSig) {
                loadGeneration += 1;
                cancelPrefetch();
                frameRequests.clear();
                legacyFallbackAttempted = false;
                legacyFallbackPromise = null;
                pointSeriesKey = "";
                fullData = null;
                mvpData = compactSkeleton(metaPayload);
                if (followNow && !isPlaying && !minuteMode) hourIdx = closestLeadIndex(mvpData);
                await loadHourFrames(activeHour, { force: true });
                reloaded = true;
              } else {
                mvpData = {
                  ...mvpData,
                  stations: metaPayload.stations || mvpData.stations,
                  eta_vectors: metaPayload.eta_vectors || mvpData.eta_vectors,
                  lead_summaries: metaPayload.lead_summaries || mvpData.lead_summaries,
                };
              }
            }
          } catch {
            /* fall through to legacy snapshot */
          }
        }
        if (!reloaded && !mvpData) {
          try {
            const legacy = await fetchLegacySnapshot();
            fullData = legacy;
            mvpData = legacy;
            if (followNow && !isPlaying && !minuteMode) hourIdx = closestLeadIndex(legacy);
          } catch {
            /* keep current state */
          }
        }
        if (liveRes.status === "fulfilled" && liveRes.value?.ok) {
          liveSnapshot = await liveRes.value.json();
        }
        if (repRes.status === "fulfilled" && repRes.value?.ok) {
          recentReports = normalizeReportsPayload(await repRes.value.json());
        }
        syncRaudalTrail();
        if (nowcastLoaded) await loadNowcast();
      } else {
        const res = await fetch(`./data/mvp_hourly.json?t=${Date.now()}`, { cache: "no-store" });
        if (res.ok) {
          const legacy = await res.json();
          fullData = legacy;
          mvpData = legacy;
        }
      }
    } catch {
      /* keep current state */
    } finally {
      nowTick = Date.now();
      refreshing = false;
    }
  }

  async function ensureNowcast(activateMinutes = false) {
    if (!nowcastLoaded) await loadNowcast();
    if (activateMinutes && nowcastEns?.leads?.length) minuteMode = true;
  }

  const dataBadge = $derived.by(() => {
    const mode = mvpData?.meta?.data_mode || "";
    if (mode === "demo_fallback") return "⚠ DEMO · sin GFS live";
    const src = mvpData?.meta?.nwp_source || "";
    const gfsCycle = formatUtcCycle(mvpData?.meta?.generated_utc);
    const gefsMatch = src.match(/GEFS\s+([0-9T:Z-]+)/);
    const gefsCycle = gefsMatch ? formatUtcCycle(gefsMatch[1]) : "";
    const parts = [];
    if (gfsCycle) parts.push(`GFS ${gfsCycle}`);
    if (gefsCycle && gefsCycle !== gfsCycle) parts.push(`GEFS ${gefsCycle}`);
    return parts.length ? parts.join(" · ") : mode || "datos";
  });

  const dataStatus = $derived.by(() => {
    const mode = mvpData?.meta?.data_mode || "";
    const live = mode.startsWith("live");
    const fetchedMin = Math.max(0, Math.round((nowTick - dataFetchedAt) / 60000));
    const freshAge =
      fetchedMin < 1
        ? "recién actualizado"
        : fetchedMin < 60
          ? `actualizado hace ${fetchedMin} min`
          : `actualizado hace ${Math.floor(fetchedMin / 60)} h`;
    const label = live
      ? "Datos"
      : mode === "demo_fallback"
        ? "DEMO"
        : "Datos";
    // Distinguish ingestion freshness ("actualizado hace 2 min") from the NWP
    // cycle label ("GFS 15 dic 06Z"): a cycle being hours old is not stale data.
    const small = live
      ? `${freshAge}${dataBadge ? ` · ${dataBadge}` : ""}`
      : mode === "demo_fallback"
        ? "DEMO · sin GFS live"
        : freshAge;
    return { live, label, age: freshAge, cycle: "", small };
  });

  function hazardActions({ rain, wind, raudal, storm }) {
    const parts = [];
    if (rain >= 55) parts.push("Evitá zonas bajas y anegables y buscá resguardo seguro.");
    if (wind >= 55) parts.push("Asegurá objetos sueltos y evitá zonas arboladas.");
    if (raudal >= 55) parts.push("Evitá cruces de arroyos y calles con historial de raudal.");
    if (storm >= 55) parts.push("Evitá espacios abiertos y buscá techo seguro.");
    return parts;
  }

  function hazardDrivers({ rain, wind, raudal, storm }) {
    const parts = [];
    if (rain >= 30) parts.push("lluvia intensa (≥15 mm/h)");
    if (wind >= 30) parts.push("ráfagas ≥70 km/h");
    if (raudal >= 30) parts.push("índice de raudal");
    if (storm >= 30) parts.push("convección organizada");
    return parts;
  }

  const drawerSummary = $derived.by(() => {
    if (!mvpData) return null;
    const sampleDept = (d) => {
      const { grid, frame } = getBestGridForPoint(mvpData, activeHour, d.lon, d.lat);
      if (!frame) return { name: d.name, rain: 0, wind: 0, raudal: 0, storm: 0 };
      return {
        name: d.name,
        rain: Math.round(sampleGridValue(frame.rain, grid, d.lon, d.lat) * 100),
        wind: Math.round(sampleGridValue(frame.wind_gust, grid, d.lon, d.lat) * 100),
        raudal: Math.round(sampleGridValue(frame.flash_flood, grid, d.lon, d.lat) * 100),
        storm: Math.round(sampleGridValue(frame.storm, grid, d.lon, d.lat) * 100),
      };
    };

    let rain = 0;
    let wind = 0;
    let raudal = 0;
    let storm = 0;
    let title = "Paraguay (Nivel Nacional)";
    let peakDept = "";

    if (drawerScope === "NAT") {
      for (const d of PY_DEPARTMENTS) {
        const s = sampleDept(d);
        if (s.rain > rain) { rain = s.rain; peakDept = d.name; }
        if (s.wind > wind) wind = s.wind;
        if (s.raudal > raudal) raudal = s.raudal;
        if (s.storm > storm) storm = s.storm;
      }
    } else {
      const d = PY_DEPARTMENTS.find((x) => x.id === drawerScope) || PY_DEPARTMENTS[1];
      const s = sampleDept(d);
      rain = s.rain;
      wind = s.wind;
      raudal = s.raudal;
      storm = s.storm;
      title = `${d.name} (${d.region})`;
    }

    const peak = Math.max(rain, wind, raudal, storm);
    const hazards = { rain, wind, raudal, storm };
    const actions = hazardActions(hazards);
    const drivers = hazardDrivers(hazards);
    let headline = "Sin amenazas significativas en este horario";
    let simpleText = "No hay señales de lluvia intensa, ráfagas ≥70 km/h, convección organizada ni raudal en este horario.";
    let badgeColor = "#22c55e";

    if (peak >= 55) {
      headline = `Amenaza alta: ${drivers.join(", ") || "revisá el detalle"}`;
      simpleText = `${peakDept ? `Mayor señal cerca de ${peakDept}. ` : ""}${actions.join(" ")}`;
      badgeColor = severityColor(peak / 100);
    } else if (peak >= 30) {
      headline = `Vigilancia: ${drivers.join(", ") || "señales moderadas"}`;
      simpleText = "Señales moderadas; mantenete atento a las actualizaciones y a los avisos oficiales de la DMH-DINAC.";
      badgeColor = severityColor(peak / 100);
    }

    return { title, rain, wind, raudal, storm, headline, simpleText, badgeColor, drivers, actions, peak };
  });

  const decisionSummary = $derived.by(() => {
    if (!mvpData) return null;
    const placeKind = pickedPoint ? "picked" : activeSavedDept ? "saved" : "default";
    const place = pickedPoint
      ? { label: pickedPoint.label || "Punto seleccionado", lon: pickedPoint.lon, lat: pickedPoint.lat }
      : activeSavedDept
        ? { label: activeSavedDept.name, lon: activeSavedDept.lon, lat: activeSavedDept.lat }
        : { label: "Asunción", lon: -57.635, lat: -25.282 };
    const regionDept = nearestDepartment(place.lon, place.lat);
    const { grid, frame } = getBestGridForPoint(mvpData, activeHour, place.lon, place.lat);
    if (!frame) return null;
    const rain = Math.round(sampleGridValue(frame.rain, grid, place.lon, place.lat) * 100);
    const wind = Math.round(sampleGridValue(frame.wind_gust, grid, place.lon, place.lat) * 100);
    const storm = Math.round(sampleGridValue(frame.storm, grid, place.lon, place.lat) * 100);
    const raudal = Math.round(sampleGridValue(frame.flash_flood, grid, place.lon, place.lat) * 100);
    const hail = isNumericArray(frame.hail_proxy)
      ? Math.round(sampleGridValue(frame.hail_proxy, grid, place.lon, place.lat) * 100)
      : 0;
    const peak = Math.max(rain, wind, storm, raudal, hail);
    const hazards = { rain, wind, raudal, storm };
    const drivers = hazardDrivers(hazards);
    const actions = hazardActions(hazards);
    const level =
      peak >= 75
        ? { label: "PELIGRO ALTO", short: "Peligro alto", color: "#b83232" }
        : peak >= 55
          ? { label: "PRECAUCIÓN", short: "Precaución", color: "#d96b27" }
          : peak >= 30
            ? { label: "VIGILANCIA", short: "Vigilancia", color: "#d4a03c" }
            : {
                label: "SIN AMENAZA SIGNIFICATIVA",
                short: "Sin amenaza",
                color: "#528a6b",
              };
    const sectorBand = (value) =>
      value >= 75
        ? { label: "Alto", color: "#b83232" }
        : value >= 55
          ? { label: "Moderado-alto", color: "#d96b27" }
          : value >= 30
            ? { label: "Vigilar", color: "#d4a03c" }
            : { label: "Bajo", color: "#528a6b" };
    const sectorRows = [
      {
        id: "drainage",
        icon: "🌊",
        label: "Drenaje / raudales",
        value: Math.max(raudal, rain),
        action: (v) =>
          v >= 55
            ? "Revisar sumideros, cruces críticos y equipos de drenaje."
            : v >= 30
              ? "Mantener guardia en puntos de anegamiento habitual."
              : "Sin acción operativa especial.",
      },
      {
        id: "power",
        icon: "⚡",
        label: "Red eléctrica",
        value: Math.max(wind, storm),
        action: (v) =>
          v >= 55
            ? "Preparar cuadrillas y revisar alimentadores expuestos."
            : v >= 30
              ? "Monitorear caída de ramas y reclamos de suministro."
              : "Operación normal.",
      },
      {
        id: "mobility",
        icon: "🚗",
        label: "Movilidad",
        value: Math.max(rain, raudal, wind),
        action: (v) =>
          v >= 55
            ? "Priorizar desvíos en calles anegadas y señalización."
            : v >= 30
              ? "Avisar a conductores sobre reducción de visibilidad."
              : "Sin restricciones previstas.",
      },
      {
        id: "outdoor",
        icon: "🌳",
        label: "Aire libre",
        value: Math.max(storm, wind, hail),
        action: (v) =>
          v >= 55
            ? "Suspender actividades al aire libre y asegurar objetos."
            : v >= 30
              ? "Revisar techos temporales y actividades expuestas."
              : "Sin cambios sugeridos.",
      },
    ].map((sector) => ({
      ...sector,
      band: sectorBand(sector.value),
      recommendation: sector.action(sector.value),
    }));
    const when = formatAsuncionDateTime(
      effectiveForecastBaseUtc(mvpData?.meta, nowTick),
      activeHour
    );
    const framePeakAt = (h) => {
      const { grid: g, frame: f } = getBestGridForPoint(mvpData, h, place.lon, place.lat);
      if (!f || !g) return null;
      const r = sampleGridValue(f.rain, g, place.lon, place.lat) * 100;
      const w = sampleGridValue(f.wind_gust, g, place.lon, place.lat) * 100;
      const s = sampleGridValue(f.storm, g, place.lon, place.lat) * 100;
      const fl = sampleGridValue(f.flash_flood, g, place.lon, place.lat) * 100;
      return Math.round(Math.max(r, w, s, fl));
    };
    const bandPeak = (hoursList) => {
      let best = 0;
      let any = false;
      for (const h of hoursList) {
        const v = framePeakAt(h);
        if (v != null) {
          any = true;
          if (v > best) best = v;
        }
      }
      if (!any) return null;
      return {
        peak: best,
        color: severityColor(best / 100),
        label: best >= 75 ? "Alto" : best >= 55 ? "Precaución" : best >= 30 ? "Vigilar" : "Bajo",
      };
    };
    const outlook = [
      { id: "0_6", window: "0–6h", ...(bandPeak([0, 1, 2, 3, 4, 5, 6]) || { peak: 0, color: "#528a6b", label: "Bajo" }) },
      { id: "6_12", window: "6–12h", ...(bandPeak([7, 8, 9, 10, 11, 12]) || { peak: 0, color: "#528a6b", label: "Bajo" }) },
      { id: "12_24", window: "12–24h", ...(bandPeak([15, 18, 21, 24]) || { peak: 0, color: "#528a6b", label: "Bajo" }) },
    ];
    const srcText = String(mvpData?.meta?.source || "");
    const consensus = srcText.includes("ECMWF") && srcText.includes("GEFS")
      ? "Multi-modelo (GFS+GEFS+ECMWF)"
      : srcText.includes("GEFS")
        ? "Ensamble (GFS+GEFS)"
        : "Grilla base";
    return {
      place: place.label,
      placeKind,
      regionLabel: `${regionDept.name} (${regionDept.region})`,
      rain,
      wind,
      storm,
      raudal,
      hail,
      peak,
      outlook,
      consensus,
      drivers,
      sectors: sectorRows,
      action: actions.length
        ? actions.join(" ")
        : drivers.length
          ? `Señales moderadas de ${drivers.join(", ")}. Seguí las actualizaciones y los avisos oficiales de la DMH-DINAC.`
          : "Seguí el pronóstico y los avisos oficiales de la DMH-DINAC.",
      level,
      when,
    };
  });

  const maxPct = $derived.by(() => {
    if (!mvpData) return 0;
    const { frame } = getRenderGridForDomain(mvpData, activeHour, domain);
    const arr = frame?.[layer] ?? [];
    let m = 0;
    for (const v of arr) if (v > m) m = v;
    return m;
  });

  // Severity per hourly step for the timeline sparkline (domain maximum).
  // Prefer the compact lead summaries so all 25 leads do not require fetching
  // every grid up front.
  const hourSeverity = $derived.by(() => {
    if (!mvpData) return [];
    const domainKey = domain === "macro_sa" ? "macro_sa" : "focus_py";
    const summaries = mvpData.lead_summaries?.[domainKey];
    if (summaries) {
      return forecastHours.map((h) => {
        const s = summaries[String(h)];
        if (!s) return 0;
        if (layer === "threat") {
          return s.peak ?? Math.max(s.rain || 0, s.storm || 0, s.wind_gust || 0, s.hail_proxy || 0, s.flash_flood || 0);
        }
        return s[layer] ?? 0;
      });
    }
    return forecastHours.map((h) => {
      const { frame } = getRenderGridForDomain(mvpData, h, domain);
      const arr = frame?.[layer] ?? [];
      let max = 0;
      for (const value of arr) if (value > max) max = value;
      return max;
    });
  });

  const sevDotColor = $derived(severityColor(maxPct / 100));

  const pickerSeries = $derived.by(() => {
    if (!pickedPoint) return [];
    if (pointSeriesData?.leads?.length) {
      const byH = new Map(pointSeriesData.leads.map((l) => [l.h, l]));
      const mapped = forecastHours
        .map((h) => byH.get(h))
        .filter(Boolean)
        .map((l) => ({
          h: l.h,
          rain: l.rain,
          storm: l.storm,
          wind_gust: l.wind_gust,
          hail_proxy: l.hail_proxy,
          flash_flood: l.flash_flood,
          threat: l.threat,
          qnh: l.qnh,
          rainMmh: l.rain_mmh,
          gustKmh: l.gust_kmh,
          salljKmh: l.sallj_kmh,
          cape: l.cape_jkg,
          raudal: l.raudal || null,
        }));
      if (mapped.length) return mapped;
    }
    if (!mvpData) return [];
    return forecastHours
      .map((h) => {
        const { grid, frame: f } = getBestGridForPoint(mvpData, h, pickedPoint.lon, pickedPoint.lat);
        if (!f) return null;
        const rain = sampleGridValue(f.rain, grid, pickedPoint.lon, pickedPoint.lat);
        const storm = sampleGridValue(f.storm, grid, pickedPoint.lon, pickedPoint.lat);
        const wind_gust = sampleGridValue(f.wind_gust, grid, pickedPoint.lon, pickedPoint.lat);
        const hail_proxy = sampleGridValue(f.hail_proxy, grid, pickedPoint.lon, pickedPoint.lat);
        const flash_flood = sampleGridValue(f.flash_flood, grid, pickedPoint.lon, pickedPoint.lat);
        const threat = Math.max(rain, storm, wind_gust, hail_proxy, flash_flood);
        const qnh = f.qnh_hpa ? samplePhysicalValue(f.qnh_hpa, grid, pickedPoint.lon, pickedPoint.lat) : null;
        const rainMmh = f.rain_mmh ? samplePhysicalValue(f.rain_mmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
        const gustKmh = f.gust_kmh ? samplePhysicalValue(f.gust_kmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
        const salljKmh = f.sallj_kmh ? samplePhysicalValue(f.sallj_kmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
        const cape = f.cape_jkg ? samplePhysicalValue(f.cape_jkg, grid, pickedPoint.lon, pickedPoint.lat) : null;
        return { h, rain, storm, wind_gust, hail_proxy, flash_flood, threat, qnh, rainMmh, gustKmh, salljKmh, cape };
      })
      .filter(Boolean);
  });

  const currentPick = $derived(pickerSeries[hourIdx] ?? null);
  const raudalLiveSource = $derived.by(() => {
    const rb = currentPick?.raudal;
    if (rb?.source) {
      return {
        kind: rb.source,
        label:
          rb.source === "observed_station"
            ? "Observado por estación"
            : rb.source === "model_forecast"
              ? "Pronóstico / modelo"
              : "Sin señal",
      };
    }
    const stations = liveSnapshot?.stations?.length
      ? liveSnapshot.stations
      : (mvpData?.stations ?? []);
    const hasObserved = stations.some(
      (s) =>
        (s.severity === "storm" || s.severity === "rain") &&
        Number(s.precip_mm) >= 5
    );
    return {
      kind: hasObserved ? "observed_station" : "model_forecast",
      label: hasObserved ? "Observado por estación" : "Pronóstico / modelo",
    };
  });
  const raudalSenNearby = $derived.by(() => {
    const ref = pickedPoint || mapView || { lon: -57.58, lat: -25.3 };
    return senPoints
      .map((p) => ({
        ...p,
        distKm: haversineKm(ref.lon, ref.lat, p.lon, p.lat),
      }))
      .sort((a, b) => a.distKm - b.distKm)
      .slice(0, 3);
  });
  const peakPick = $derived.by(() => {
    if (!pickerSeries.length) return null;
    return pickerSeries.reduce((best, item) => (item.threat > best.threat ? item : best));
  });
  const nearbyStationHit = $derived.by(() => {
    if (!pickedPoint || pickedPoint.station) return null;
    const list = liveSnapshot?.stations?.length ? liveSnapshot.stations : (mvpData?.stations ?? []);
    return nearestStation(list, pickedPoint.lon, pickedPoint.lat, 80);
  });
  const nearbyReportHits = $derived.by(() => {
    if (!pickedPoint || pickedPoint.station?.hazard) return [];
    return nearbyReports(recentReports, pickedPoint.lon, pickedPoint.lat, 15);
  });
  const nowcastMotionSummary = $derived.by(() => {
    const motion = nowcastEns?.motion ?? nowcastDet?.motion;
    if (!motion) return "";
    const speed =
      motion.base_speed_kmh ??
      (Number.isFinite(motion.candidates?.blend?.u_kmh) && Number.isFinite(motion.candidates?.blend?.v_kmh)
        ? Math.hypot(motion.candidates.blend.u_kmh, motion.candidates.blend.v_kmh)
        : null);
    const dir = compassDirection(motion.base_dir_to_deg ?? motion.dir_to_deg);
    if (speed == null && !dir) return "";
    const parts = [];
    if (dir) parts.push(`hacia el ${dir}`);
    if (speed != null) parts.push(`~${Math.round(speed)} km/h`);
    return `Desplazamiento: ${parts.join(" a ")}.`;
  });
  const watchWarning = $derived(classifyWatchWarning(currentPick, activeHour));
  // A demo fallback has no NWP behind it: its percentages are placeholders,
  // never a forecast. The point sheet must say so instead of drawing zeros.
  const isDemoData = $derived(mvpData?.meta?.data_mode === "demo_fallback");
  const nowcastPending = $derived(
    !isDemoData &&
      !nowcastAtPoint.length &&
      (nowcastLoading || (nowcastLoaded && nowcastStatus !== "ready"))
  );

  const localSearchHits = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return [];
    return PY_DISTRICTS.filter((d) => d.label.toLowerCase().includes(q)).slice(0, 6);
  });

  async function runRemoteSearch() {
    if (STATIC_MODE) return;
    const q = searchQuery.trim();
    if (q.length < 2) return;
    try {
      const res = await fetch(`/api/search?q=${encodeURIComponent(q)}`);
      if (res.ok) remoteHits = await res.json();
    } catch { /* ignore */ }
  }

  function jumpToPlace(hit) {
    searchExpanded = false;
    searchQuery = "";
    remoteHits = [];
    domain = "focus_py";
    flyTo(hit.lon, hit.lat, 10.5);
    selectPoint(hit.lon, hit.lat, hit.label, null, false);
  }

  const svgPoints = $derived.by(() => {
    if (!pickerSeries.length) return [];
    const w = 320, hSvg = 72, padX = 14, padY = 10;
    const usableW = w - padX * 2;
    const usableH = hSvg - padY * 2 - 12;
    const stepX = usableW / (pickerSeries.length - 1);
    return pickerSeries.map((s, idx) => {
      const raw =
        meteogramTab === "rain"
          ? (s.rainMmh ?? 0) / 30
          : meteogramTab === "wind"
            ? (s.gustKmh ?? 0) / 120
            : s.threat;
      const displayLabel =
        meteogramTab === "rain"
          ? (s.rainMmh != null ? `${s.rainMmh.toFixed(1)} mm/h` : "N/D")
          : meteogramTab === "wind"
            ? (s.gustKmh != null ? `${Math.round(s.gustKmh)} km/h` : "N/D")
            : `${Math.round(Math.max(0, Math.min(1, s.threat ?? 0)) * 100)}%`;
      const val = Math.max(0, Math.min(1, raw));
      const x = padX + idx * stepX;
      const y = padY + usableH * (1 - val);
      const yQnh = s.qnh != null
        ? padY + usableH * (1 - Math.max(0, Math.min(1, (s.qnh - 996) / 18)))
        : null;
      const barW = Math.max(4, Math.min(14, stepX * 0.62));
      return { x, y, yQnh, val, displayLabel, qnh: s.qnh, h: s.h, barW, barH: Math.max(2, padY + usableH - y) };
    });
  });

  function toggleStations() {
    stationsVisible = !stationsVisible;
    try {
      localStorage.setItem("ara_stations_visible", stationsVisible ? "1" : "0");
    } catch {
      /* private mode */
    }
  }

  // Keep the next few 30-minute GOES frames warm in the browser cache so the
  // loop does not stall waiting for each ~100 kB PNG over the network.
  function preloadSatFramesAhead() {
    if (!satVisible || satFrames.length <= 1 || typeof Image === "undefined") return;
    const total = satFrames.length;
    const current = satFrameIdx >= 0 && satFrameIdx < total ? satFrameIdx : total - 1;
    for (let step = 1; step <= 3; step += 1) {
      const frame = satFrames[(current + step) % total];
      const url = frame?.url;
      if (!url || satPreloaded.has(url)) continue;
      satPreloaded.add(url);
      const img = new Image();
      img.decoding = "async";
      img.onerror = () => satPreloaded.delete(url);
      img.src = url;
    }
  }

  $effect(() => {
    if (!satVisible) return;
    void satFrames;
    void satFrameIdx;
    void satCadenceMin;
    preloadSatFramesAhead();
  });

  async function loadSatFrames() {
    if (STATIC_MODE || !satIrAvailable) return;
    try {
      const [framesRes, motionRes] = await Promise.all([
        fetch("/api/goes/frames.json?cadence_min=30", { cache: "no-store" }),
        fetch("/api/goes/motion.json", { cache: "no-store" }).catch(() => null),
      ]);
      if (framesRes.ok) {
        const data = await framesRes.json();
        const cadence = Number(data?.cadence_min);
        if (Number.isFinite(cadence) && cadence > 0) satCadenceMin = cadence;
        if (Array.isArray(data.frames)) {
          satPreloaded = new Set();
          stopSatPlay();
          satFrames = data.frames;
          // Always open on the newest available frame; the user can press
          // Play/Bucle to animate the trend from there.
          satFrameIdx = Math.max(0, satFrames.length - 1);
        }
      }
      if (motionRes?.ok) {
        const m = await motionRes.json();
        if (m && (Number.isFinite(m.speed_kmh) || Number.isFinite(m.u_kmh))) {
          goesMotion = m;
        }
      }
    } catch {
      /* optional satellite loop */
    }
  }

  function stopSatPlay() {
    if (satPlayTimer) {
      clearTimeout(satPlayTimer);
      satPlayTimer = null;
    }
    satPlaying = false;
  }

  function scheduleNextSatTick() {
    if (!satPlaying || satFrames.length <= 1) return;
    const atLast = satFrameIdx >= satFrames.length - 1;
    const delay = atLast ? Math.max(1400, satSpeedMs * 3) : satSpeedMs;
    satPlayTimer = setTimeout(() => {
      if (!satPlaying || !satFrames.length) return;
      satFrameIdx = (satFrameIdx + 1) % satFrames.length;
      scheduleNextSatTick();
    }, delay);
  }

  function toggleSatPlay() {
    if (satPlaying) {
      stopSatPlay();
      return;
    }
    if (satFrames.length <= 1) return;
    if (isPlaying) togglePlay();
    satPlaying = true;
    scheduleNextSatTick();
  }

  function setSatSpeed(ms) {
    satSpeedMs = ms;
    if (satPlaying) {
      if (satPlayTimer) {
        clearTimeout(satPlayTimer);
        satPlayTimer = null;
      }
      scheduleNextSatTick();
    }
  }

  function jumpSatLatest() {
    stopSatPlay();
    if (satFrames.length > 0) {
      satFrameIdx = satFrames.length - 1;
    }
  }

  function toggleSatellite() {
    if (!satAvailable) {
      geoError = "Satélite no disponible: el servidor no expone IR ni GLM.";
      return;
    }
    satVisible = !satVisible;
    if (satVisible) {
      stopSatPlay();
      layersOpen = true;
      if (satFrames.length) satFrameIdx = satFrames.length - 1;
      void loadSatFrames();
    } else {
      stopSatPlay();
    }
  }

  function switchDomain(next) {
    domain = next;
    if (next === "focus_py") {
      flyTo(-57.6, -24.5, 4.9);
    } else {
      flyTo(-59.0, -21.0, 2.7);
      // Continental context: show GOES-19 IR + GLM when entering the macro view.
      if (satAvailable && !satVisible) {
        satVisible = true;
        void loadSatFrames();
      }
    }
  }

  function togglePlay() {
    if (isPlaying) {
      clearInterval(playTimer);
      playTimer = null;
      isPlaying = false;
      return;
    }
    followNow = false;
    isPlaying = true;
    playTimer = setInterval(() => {
      if (minuteMode && nowcastLeads.length) {
        minuteIdx = (minuteIdx + 1) % nowcastLeads.length;
      } else {
        hourIdx = (hourIdx + 1) % forecastHours.length;
      }
    }, 1100);
  }

  async function resolveExactPlace(lon, lat, prefix = "") {
    if (STATIC_MODE) return;
    try {
      const res = await fetch(`/api/reverse?lat=${lat.toFixed(5)}&lon=${lon.toFixed(5)}`);
      if (res.ok) {
        const data = await res.json();
        if (data.label && pickedPoint && Math.abs(pickedPoint.lon - lon) < 1e-4 && Math.abs(pickedPoint.lat - lat) < 1e-4) {
          pickedPoint = { ...pickedPoint, label: prefix ? `${prefix} · ${data.label}` : data.label };
        }
      }
    } catch { /* keep fallback */ }
  }

  // Smoothly fade map legends/tooltips off when the map is panned/zoomed/tapped.
  function handleMapInteract() {
    if (layersOpen) layersOpen = false;
    if (legendOpen) legendOpen = false;
    if (fabMenuOpen) fabMenuOpen = false;
    if (mapHintOpen) dismissMapHint();
  }

  function selectPoint(lon, lat, label, station = null, resolvePlace = false) {
    geoError = "";
    saveStatus = "";
    if (mapHintOpen) dismissMapHint();
    pickedPoint = { lon, lat, label, station };
    sheetOpen = true;
    if (resolvePlace) {
      resolveExactPlace(lon, lat, label.startsWith("📍") ? "📍" : "");
    }
  }

  function handleMapPick({ lon, lat, label, station = null, resolvePlace = false }) {
    selectPoint(lon, lat, label, station, resolvePlace);
  }

  function locateUser() {
    if (!navigator.geolocation) {
      geoError = "Tu navegador no soporta geolocalización.";
      return;
    }
    locating = true;
    geoError = "";
    navigator.geolocation.getCurrentPosition(
      (pos) => {
        locating = false;
        const { longitude: lon, latitude: lat, accuracy } = pos.coords;
        domain = "focus_py";
        flyTo(lon, lat, 9.2);
        selectPoint(lon, lat, `📍 Mi ubicación (±${Math.round(accuracy)} m)`, null, true);
      },
      (err) => {
        locating = false;
        geoError =
          err.code === 1
            ? "Permiso de ubicación denegado."
            : "No se pudo obtener tu ubicación exacta.";
      },
      { enableHighAccuracy: true, timeout: 10000, maximumAge: 60000 }
    );
  }

  function handleSelectDepartment(dept) {
    bulletinOpen = false;
    domain = "focus_py";
    flyTo(dept.lon, dept.lat, 6.4);
    selectPoint(dept.lon, dept.lat, `${dept.name} (${dept.region})`);
  }

  function syncPlaces() {
    places = listPlaces();
    activeSaved = activePlace();
  }

  function openActiveSaved() {
    if (!activeSavedDept) return;
    flyTo(activeSavedDept.lon, activeSavedDept.lat, 6.4);
    selectPoint(
      activeSavedDept.lon,
      activeSavedDept.lat,
      `${activeSavedDept.name} (${activeSavedDept.region})`,
    );
  }

  function savePickedPlace() {
    if (!pickedPoint) return;
    const dept = nearestDepartment(pickedPoint.lon, pickedPoint.lat);
    const label = (pickedPoint.label || dept.name).split(",")[0].slice(0, 32);
    savePlace({ label, deptId: dept.id });
    syncPlaces();
    saveStatus = `Guardado: ${label} (${dept.name})`;
  }

  function openReportHere(hazard = null) {
    reportInitialHazard = hazard;
    reportOpen = true;
  }

  function whatsAppSummary() {
    const usePoint = Boolean(sheetOpen && pickedPoint && currentPick);
    const dept = usePoint
      ? nearestDepartment(pickedPoint.lon, pickedPoint.lat)
      : (activeSavedDept || PY_DEPARTMENTS[1]);
    const placeName = usePoint
      ? `${pickedPoint.label.replace(/^📍\s*/, "")} (${dept.name})`
      : dept.name;
    const pct = usePoint
      ? Math.round((currentPick.threat ?? 0) * 100)
      : hudThreat.pct;
    const level = pct >= 75 ? "🔴 Alto" : pct >= 50 ? "🟠 Medio" : pct >= 30 ? "🟡 Vigilar" : "🟢 Sin amenaza";
    const lines = [
      `*Ára Alert · ${placeName}*`,
      `${level} · ${pct}% de amenaza (+${activeHour}h)`,
    ];
    if (isDemoData) {
      lines.push("⚠ Datos de demostración: no usar como pronóstico.");
    } else if (usePoint) {
      const extras = [];
      if (currentPick.rainMmh != null && currentPick.rainMmh >= 0.5) {
        extras.push(`lluvia ~${currentPick.rainMmh.toFixed(1)} mm/h`);
      }
      if (currentPick.gustKmh != null && currentPick.gustKmh >= 30) {
        extras.push(`ráfagas ~${Math.round(currentPick.gustKmh)} km/h`);
      }
      if (extras.length) lines.push(`Estimado: ${extras.join(" · ")}`);
    } else if (drawerSummary?.headline) {
      lines.push(drawerSummary.headline);
    }
    lines.push(`Mapa: ${window.location.origin}/?dept=${dept.id}&h=${activeHour}`);
    lines.push("Experimental · No oficial DMH-DINAC");
    return lines.join("\n");
  }

  async function copyWhatsApp() {
    const text = whatsAppSummary();
    try {
      if (navigator.share) {
        await navigator.share({ title: "Ára Alert", text });
        saveStatus = "Compartido.";
        return;
      }
      await navigator.clipboard.writeText(text);
      saveStatus = "Resumen copiado para WhatsApp.";
    } catch {
      saveStatus = "No se pudo copiar; seleccioná el texto manualmente.";
    }
  }

  function closestLeadIndex(load, nowMs = Date.now()) {
    const base = load?.meta?.generated_utc;
    const leads = load?.meta?.forecast_hours ?? [];
    if (!base || !leads.length) return 0;
    const t0 = new Date(base).getTime();
    if (Number.isNaN(t0)) return 0;
    let best = 0;
    let bestDiff = Infinity;
    leads.forEach((h, i) => {
      const diff = Math.abs(t0 + h * 3600000 - nowMs);
      if (diff < bestDiff) {
        bestDiff = diff;
        best = i;
      }
    });
    return best;
  }

  function applyClosestLead() {
    if (!mvpData) return;
    const idx = closestLeadIndex(mvpData);
    if (idx !== hourIdx) hourIdx = idx;
  }

  /**
   * Apply a validated `?layer=&mode=&domain=&h=` selection on top of the live
   * defaults. `h` is matched against `meta.forecast_hours`, so a link from an
   * older model cycle cannot point at a lead this cycle does not carry.
   */
  function applySharedView(shared, load) {
    if (!shared) return;
    if (shared.layer) {
      layer = shared.layer;
      if (shared.mode) {
        if (shared.layer === "rain") rainMode = shared.mode;
        else if (shared.layer === "storm") stormMode = shared.mode;
        else if (shared.layer === "wind_gust") windMode = shared.mode;
        else if (shared.layer === "flash_flood") raudalMode = shared.mode;
      }
    }
    if (shared.domain) {
      domain = shared.domain;
      // The camera is not part of the shared state, but a link that asks for
      // the other domain must not open on the default camera.
      if (shared.domain === "focus_py") flyTo(-57.6, -24.5, 4.9);
      else if (shared.domain === "macro_sa") flyTo(-59.0, -21.0, 2.7);
    }
    if (shared.h != null) {
      const leads = load?.meta?.forecast_hours ?? [];
      const idx = leads.indexOf(shared.h);
      if (idx >= 0) hourIdx = idx;
      // A shared lead is an explicit choice: keep auto-follow from snapping
      // the timeline back to "now" on the next tick.
      followNow = false;
    }
    if (shared.dept) {
      const dept = PY_DEPARTMENTS.find((d) => d.id === shared.dept);
      if (dept) {
        domain = "focus_py";
        flyTo(dept.lon, dept.lat, 7.2);
        selectPoint(dept.lon, dept.lat, `${dept.name}, Paraguay`, null, false);
      }
    }
  }

  function fallbackCopy(text) {
    try {
      const area = document.createElement("textarea");
      area.value = text;
      area.setAttribute("readonly", "");
      area.style.position = "fixed";
      area.style.top = "-1000px";
      area.style.opacity = "0";
      document.body.appendChild(area);
      area.select();
      const ok = document.execCommand("copy");
      document.body.removeChild(area);
      return ok;
    } catch {
      return false;
    }
  }

  function flashShareStatus(status) {
    shareStatus = status;
    if (shareTimer) clearTimeout(shareTimer);
    shareTimer = setTimeout(() => {
      shareStatus = "idle";
      shareTimer = null;
    }, 1500);
  }

  async function copyShareLink() {
    // Rewrite once more so the copied href reflects the current view even if
    // the URL effect has not flushed yet.
    writeViewState({ layer, mode: activeMode, domain, h: followNow ? null : activeHour });
    const href = window.location.href;
    let ok = false;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(href);
        ok = true;
      }
    } catch {
      ok = false;
    }
    if (!ok) ok = fallbackCopy(href);
    flashShareStatus(ok ? "copied" : "error");
  }

  // Non-critical metadata (sources, stations, GOES feed/products) is fetched
  // in parallel and applied as each response arrives. It must never block the
  // hourly grid or the first map frame: /api/goes/glm.json alone can take >2 s.
  async function loadAuxiliaryData() {
    const load = async (url, apply) => {
      try {
        const res = await fetch(url);
        if (res.ok) apply(await res.json());
      } catch {
        /* optional metadata */
      }
    };
    await Promise.allSettled([
      load("/api/sources", (data) => { sources = data; }),
      load("/api/stations/live", (data) => {
        liveSnapshot = data;
        syncRaudalTrail();
      }),
      load("/api/goes/glm.json", (data) => {
        glmMeta = data;
        satGlmAvailable = (data?.n_flashes || 0) > 0;
      }),
      load("/api/goes/products.json", (data) => {
        // Do not probe c13.png with a HEAD request: a missing IR artifact would
        // still surface a 404 in the console. The quantitative products summary
        // is the availability signal for C13; GLM can exist without the IR PNG.
        satIrAvailable = data?.bands?.C13?.status === "ok";
        satIrVersion = data?.generated_utc || data?.frame_utc || "";
      }),
    ]);
  }

  function handleOnline() { offline = false; }
  function handleOffline() { offline = true; }

  function handleGlobalKeydown(e) {
    const tag = e.target?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || e.target?.isContentEditable) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === " ") {
      e.preventDefault();
      if (satVisible && satFrames.length > 1) toggleSatPlay();
      else togglePlay();
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      if (satVisible && satFrames.length > 1) {
        stopSatPlay();
        const cur = satFrameIdx >= 0 ? satFrameIdx : satFrames.length - 1;
        satFrameIdx = (cur + 1) % satFrames.length;
      } else if (minuteMode && nowcastLeads.length) {
        minuteIdx = Math.min(nowcastLeads.length - 1, minuteIdx + 1);
      } else if (forecastHours.length) {
        followNow = false;
        hourIdx = Math.min(forecastHours.length - 1, hourIdx + 1);
      }
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      if (satVisible && satFrames.length > 1) {
        stopSatPlay();
        const cur = satFrameIdx >= 0 ? satFrameIdx : satFrames.length - 1;
        satFrameIdx = (cur - 1 + satFrames.length) % satFrames.length;
      } else if (minuteMode && nowcastLeads.length) {
        minuteIdx = Math.max(0, minuteIdx - 1);
      } else if (forecastHours.length) {
        followNow = false;
        hourIdx = Math.max(0, hourIdx - 1);
      }
    } else if (e.key === "1") layer = "threat";
    else if (e.key === "2") layer = "rain";
    else if (e.key === "3") layer = "storm";
    else if (e.key === "4") layer = "wind_gust";
    else if (e.key === "5") layer = "hail_proxy";
    else if (e.key === "6") layer = "flash_flood";
    else if (e.key === "s" || e.key === "S") toggleSatellite();
  }

  onMount(async () => {
    window.addEventListener("keydown", handleGlobalKeydown);
    places = migrateLegacyPlaces();
    activeSaved = activePlace();
    window.addEventListener("ara-places-changed", syncPlaces);
    window.addEventListener("online", handleOnline);
    window.addEventListener("offline", handleOffline);
    void loadClimateHydroOverlays();
    offline = !navigator.onLine;
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      particlesEnabled = false;
      isPlaying = false;
    }
    slowBootTimer = setTimeout(() => {
      if (!mvpData) slowBoot = true;
    }, 4000);
    const searchParams = new URLSearchParams(window.location.search);
    if (searchParams.get("avisos") === "1") {
      alertsOpen = true;
    }
    const deptParam = searchParams.get("dept");
    if (deptParam) {
      const targetDept = PY_DEPARTMENTS.find(
        (d) => d.id.toUpperCase() === deptParam.trim().toUpperCase()
      );
      if (targetDept) {
        pickedPoint = {
          lon: targetDept.lon,
          lat: targetDept.lat,
          label: `${targetDept.name}, Paraguay`,
          station: null,
        };
        sheetOpen = true;
      }
    }

    let loaded = null;
    if (!STATIC_MODE) {
      // Start optional metadata immediately, in parallel with the map payload.
      void loadAuxiliaryData();
      // Compact meta payload (~few kB) + one binary frame on demand. If the
      // compact endpoints are not deployed yet, fall back to the legacy full
      // snapshot once.
      try {
        const metaRes = await fetch("/api/mvp_hourly.meta.json");
        if (metaRes.ok) {
          const metaPayload = await metaRes.json();
          if (metaPayload?.meta) loaded = compactSkeleton(metaPayload);
        }
      } catch { /* legacy fallback below */ }
      if (!loaded) {
        try {
          loaded = await fetchLegacySnapshot();
          fullData = loaded;
        } catch { /* demo fallback below */ }
      }
    }
    if (!loaded) {
      const dataRes = await fetch("./data/mvp_hourly.json");
      loaded = await dataRes.json();
      fullData = loaded;
    }

    mvpData = loaded;
    dataFetchedAt = Date.now();
    syncRaudalTrail();
    // Open on the step closest to the current time, not the cycle's +0 h.
    // A GFS 00Z cycle starts at 21:00 PY the previous day; +0 h is the model
    // initial time, not "now".
    hourIdx = closestLeadIndex(loaded);

    // A shared link wins over the defaults and the camera/domain choice:
    // it encodes an explicit layer, sub-mode, domain and forecast lead.
    applySharedView(sharedView, loaded);
    if (!STATIC_MODE && !hasAllFrames(mvpData)) {
      const h = forecastHours[hourIdx] ?? activeHour;
      await loadHourFrames(h);
    }

    if (!STATIC_MODE) {
      const loadStations = async () => {
        try {
          const res = await fetch("/api/stations/live");
          if (res.ok) {
            liveSnapshot = await res.json();
            syncRaudalTrail();
          }
        } catch {
          /* keep the last snapshot */
        }
      };
      // The initial station snapshot was already requested by loadAuxiliaryData().
      stationsTimer = setInterval(loadStations, 300000);
      // The NWP cycle changes every 6 h and the server reloads artifacts on a
      // 10 min cadence. Poll the same cadence so an open tab never keeps a
      // stale cycle until the user reloads the page.
      const loadMvp = async () => {
        try {
          const res = await fetch("/api/mvp_hourly.meta.json", { cache: "no-cache" });
          if (!res.ok) return;
          const metaPayload = await res.json();
          if (!metaPayload?.meta) return;
          dataFetchedAt = Date.now();
          if (metaSignature(metaPayload) !== metaSignature(mvpData)) {
            loadGeneration += 1;
            cancelPrefetch();
            frameRequests.clear();
            legacyFallbackAttempted = false;
            legacyFallbackPromise = null;
            pointSeriesKey = "";
            fullData = null;
            mvpData = compactSkeleton(metaPayload);
            if (followNow && !isPlaying && !minuteMode) {
              hourIdx = closestLeadIndex(mvpData);
            }
            await loadHourFrames(activeHour);
          } else {
            // Same NWP cycle: refresh the small metadata (stations/ETA/lead
            // summaries) without re-downloading grid frames.
            mvpData = {
              ...mvpData,
              stations: metaPayload.stations || mvpData.stations,
              eta_vectors: metaPayload.eta_vectors || mvpData.eta_vectors,
              lead_summaries: metaPayload.lead_summaries || mvpData.lead_summaries,
            };
            syncRaudalTrail();
          }
        } catch {
          /* keep the last live payload */
        }
      };
      nwpTimer = setInterval(loadMvp, 600000);
      // The 0-60 min ensemble is multi-megabyte: load it only after the user
      // asks for minute mode, opens the nowcast panel or selects Raudal.
      nowcastTimer = setInterval(() => {
        if (nowcastLoaded) void loadNowcast();
      }, 600000);
      const loadReports = async () => {
        try {
          const res = await fetch("/api/reports?format=geojson");
          if (res.ok) {
            const payload = await res.json();
            recentReports = normalizeReportsPayload(payload);
            syncRaudalTrail();
          }
        } catch {
          /* reports are optional */
        }
      };
      loadReports();
      reportsTimer = setInterval(loadReports, 60000);
      try {
        const senRes = await fetch("/data/raudal_sen_points.geojson");
        if (senRes.ok) {
          const payload = await senRes.json();
          senPoints = (payload.features || [])
            .map((f) => {
              const coords = f.geometry?.coordinates || [];
              const p = f.properties || {};
              if (!Number.isFinite(Number(coords[0])) || !Number.isFinite(Number(coords[1]))) return null;
              return { ...p, lon: Number(coords[0]), lat: Number(coords[1]) };
            })
            .filter(Boolean);
        }
      } catch {
        /* optional reference points */
      }
      // Age/prune the trail every minute even if no station/report poll lands.
      trailTimer = setInterval(() => {
        syncRaudalTrail();
      }, 60000);
    }

    // Keep the clock-based labels and the auto-follow state fresh even in
    // static mode. Scrubbing the timeline or pressing play pauses auto-follow
    // until the user presses Ahora.
    followTimer = setInterval(() => {
      nowTick = Date.now();
      if (followNow && !isPlaying && !minuteMode) applyClosestLead();
    }, 60000);
  });

  onDestroy(() => {
    if (typeof window !== "undefined") {
      window.removeEventListener("keydown", handleGlobalKeydown);
      window.removeEventListener("ara-places-changed", syncPlaces);
      window.removeEventListener("online", handleOnline);
      window.removeEventListener("offline", handleOffline);
    }
    if (playTimer) clearInterval(playTimer);
    stopSatPlay();
    if (reportsTimer) clearInterval(reportsTimer);
    if (stationsTimer) clearInterval(stationsTimer);
    if (nowcastTimer) clearInterval(nowcastTimer);
    if (nwpTimer) clearInterval(nwpTimer);
    if (followTimer) clearInterval(followTimer);
    if (trailTimer) clearInterval(trailTimer);
    if (shareTimer) clearTimeout(shareTimer);
    if (slowBootTimer) clearTimeout(slowBootTimer);
    if (activeFrameLoadTimer) clearTimeout(activeFrameLoadTimer);
    if (urlSyncTimer) clearTimeout(urlSyncTimer);
    cancelPrefetch();
  });
</script>

<a class="skip-link" href="#map">Saltar al mapa interactivo</a>

<div class="sr-only">
  <h1>Ára Alert — nowcasting de tormentas, viento y lluvia torrencial para Paraguay</h1>
  <p>
    Mapa interactivo de alerta temprana experimental para todo el Paraguay (17 departamentos y Asunción).
    Capas de lluvia, tormenta, viento, granizo y raudal con horizonte de 0 a 18 horas. No oficial DMH-DINAC.
  </p>
  <nav aria-label="Información del proyecto">
    <a href="/sobre/">Sobre Ára Alert</a>
    <a href="/metodologia/">Metodología</a>
    <a href="/comparativa/">Comparativa regional</a>
    <a href="/faq/">Preguntas frecuentes</a>
    <a href="/datos/">Datos y licencias</a>
    <a href="/calibracion/">Calibración de raudal</a>
    <a href="/agentes/">API y agentes</a>
    <a href="/privacidad/">Privacidad y descargos</a>
  </nav>
</div>

<MapCanvas
  data={mvpData}
  nowcast={nowcastOverlay}
  raudalNowcast={nowcastField}
  {windMode}
  {rainMode}
  {stormMode}
  {raudalMode}
  {domain}
  {layer}
  {activeHour}
  {showFullField}
  {particlesEnabled}
  bind:stationsVisible
  bind:aedesVisible
  bind:hydroVisible
  {hydroDayOffset}
  {weathernextData}
  {hydroData}
  onSelectHydro={(g) => {
    selectedAedesDept = null;
    selectedHydroGauge = g;
  }}
  onSelectAedes={(d) => {
    selectedHydroGauge = null;
    selectedAedesDept = d;
  }}
  bind:satVisible
  {satIrAvailable}
  {satIrVersion}
  {satFrameUrl}
  {satGlmAvailable}
  {satIsLatest}
  {satOpacity}
  {glmMeta}
  {goesMotion}
  {liveSnapshot}
  reports={recentReports}
  raudalTrail={raudalTrailFeatures}
  {reportsVisible}
  {pickedPoint}
  {raudalPointsVisible}
  view={mapView}
  onPick={handleMapPick}
  onHover={(p) => (hoverProbe = p)}
  onMapInteract={handleMapInteract}
/>

{#if satVisible}
  <div
    class="sat-time-hud"
    role="status"
    aria-live="polite"
    style="position:fixed;top:calc(12px + var(--safe-top, 0px));left:50%;transform:translateX(-50%);z-index:16;display:flex;flex-direction:column;gap:4px;min-width:214px;max-width:min(350px, calc(100vw - 120px));padding:7px 12px 8px;border-radius:12px;background:var(--glass-strong);border:1px solid var(--border-strong);color:var(--text);font-family:var(--font-sans);backdrop-filter:blur(12px);box-shadow:0 8px 24px rgba(0,0,0,0.45);pointer-events:auto;"
  >
    <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;">
      <div style="display:flex;align-items:center;gap:7px;min-width:0;">
        <span
          style="width:7px;height:7px;border-radius:50%;flex-shrink:0;background:{satMeta.isLatest ? 'var(--accent)' : 'var(--sev-mod)'};box-shadow:0 0 0 3px {satMeta.isLatest ? 'rgba(91,155,213,0.22)' : 'rgba(212,160,60,0.22)'};"
        ></span>
        <span style="font-size:13px;font-weight:700;letter-spacing:-0.01em;white-space:nowrap;">
          {#if satMeta.valid}
            {satMeta.dayLabel} <span class="mono-num">{satMeta.pyTime}</span> PY
          {:else}
            GOES-19 en vivo
          {/if}
        </span>
        {#if satMeta.valid}
          <span class="mono-num" style="font-size:10.5px;color:var(--muted);white-space:nowrap;">
            {satMeta.utcTime} UTC
          </span>
        {/if}
      </div>
      {#if satFrames.length > 1}
        <div style="display:flex;align-items:center;gap:4px;flex-shrink:0;">
          <button
            type="button"
            class="bm-tab"
            style="padding:2px 7px;font-size:10.5px;display:inline-flex;align-items:center;gap:3px;background:var(--surface-elevated);border-color:var(--border-strong);color:var(--text);"
            onclick={toggleSatPlay}
            aria-label={satPlaying ? "Pausar satélite" : "Reproducir satélite"}
            title="Espacio: Play/Pausa · ←/→: Cuadro"
          >
            <Icon name={satPlaying ? "pause" : "play"} size={10} />
            {satPlaying ? "Pausa" : "Play"}
          </button>
          {#if !satMeta.isLatest}
            <button
              type="button"
              class="bm-tab"
              style="padding:2px 7px;font-size:10.5px;color:var(--accent);background:rgba(91,155,213,0.14);border-color:rgba(91,155,213,0.42);"
              onclick={jumpSatLatest}
              title="Ir a la imagen más reciente"
            >
              En vivo
            </button>
          {/if}
        </div>
      {/if}
    </div>
    <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;font-size:10.5px;color:var(--muted);">
      <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">
        {satMeta.relativeLabel}{satFrames.length > 1 ? ` · c/${satCadenceMin} min` : ""}
      </span>
      {#if satFrames.length > 1}
        <span class="mono-num" style="flex-shrink:0;color:var(--muted);">
          {satMeta.indexLabel} · {satMeta.spanLabel}
        </span>
      {/if}
    </div>
    {#if satFrames.length > 1}
      <div style="width:100%;height:3px;border-radius:999px;background:rgba(255,255,255,0.1);overflow:hidden;">
        <div
          style="height:100%;width:{satMeta.progressPct}%;background:{satMeta.isLatest ? 'var(--accent)' : 'var(--sev-mod)'};transition:width 140ms linear;"
        ></div>
      </div>
    {/if}
  </div>
{/if}

{#if hoverReadout}
  <div
    class="mono-num hover-readout"
    aria-hidden="true"
    style="position:fixed;left:12px;bottom:calc(126px + var(--safe-bottom));z-index:14;display:inline-flex;align-items:center;gap:7px;padding:4px 9px;border-radius:999px;background:var(--glass-strong);border:1px solid var(--border-strong);color:var(--text);font-size:10.5px;pointer-events:none;backdrop-filter:blur(10px);"
  >
    <span style="width:7px;height:7px;border-radius:50%;background:{hoverReadout.color};"></span>
    <strong>{hoverReadout.summary}</strong>
    <span style="color:{hoverReadout.color};font-weight:700;">{hoverReadout.levelLabel}</span>
    {#if hoverReadout.sourceLabel}
      <span class="hover-source">{hoverReadout.sourceLabel} · {hoverReadout.validLabel} PY</span>
    {/if}
    <span style="color:var(--muted);">{hoverReadout.coords}</span>
  </div>
  {#if hoverReadout.activeArea && hoverReadout.x != null && hoverReadout.y != null && !pickedPoint}
    <div
      class="hover-area-tip"
      role="tooltip"
      style={`left:${Math.min(Math.max(12, hoverReadout.x + 16), (typeof window !== "undefined" ? window.innerWidth : 1200) - 260)}px;top:${Math.max(12, hoverReadout.y - 12)}px;`}
    >
      <div class="hover-area-head">
        <span class="hover-area-dot" style={`background:${hoverReadout.color}`}></span>
        <strong>{hoverReadout.summary}</strong>
        <span class="hover-area-lvl" style={`color:${hoverReadout.color}`}>{hoverReadout.levelLabel}</span>
      </div>
      {#if hoverReadout.driver}
        <p class="hover-area-driver">{hoverReadout.driver}</p>
      {/if}
      {#if hoverReadout.meaning}
        <p class="hover-area-desc">{hoverReadout.meaning}</p>
      {/if}
    </div>
  {/if}
{/if}

{#if !mvpData}
  <div class="boot-skeleton" role="status" aria-live="polite">
    <span class="status-dot"></span>
    <span>Cargando pronóstico…</span>
    <span class="boot-bar" aria-hidden="true"></span>
    {#if slowBoot}
      <button
        class="bm-tab"
        type="button"
        style="margin-left:6px;pointer-events:auto;"
        onclick={() => { scienceOpen = true; slowBoot = false; }}
      >
        📶 ¿Conexión lenta? Abrir modo texto 3G
      </button>
    {/if}
  </div>
{/if}

<header class="topbar">
  <div class="topbar-left">
    <button
      class="circle-icon-btn"
      onclick={() => (drawerOpen = !drawerOpen)}
      aria-label="Abrir menú de Ára Alert"
      title="Menú Ára Alert (Experimental · NO OFICIAL DMH)"
    >
      <svg
        viewBox="0 0 24 24"
        width="20"
        height="20"
        fill="none"
        stroke="currentColor"
        stroke-width="2.2"
        stroke-linecap="round"
        aria-hidden="true"
      >
        <line x1="4" y1="7" x2="20" y2="7" />
        <line x1="4" y1="12" x2="20" y2="12" />
        <line x1="4" y1="17" x2="20" y2="17" />
      </svg>
    </button>
  </div>
  <div class="topbar-actions">
    <button
      type="button"
      class="circle-icon-btn top-refresh-btn"
      class:spinning={refreshing}
      onclick={() => void refreshMapData(true)}
      disabled={refreshing}
      aria-label={refreshing ? "Actualizando datos del mapa…" : "Actualizar datos del mapa"}
      title="Actualizar datos del mapa"
    >
      <Icon name="refresh" size={17} />
    </button>
  </div>
</header>

  <div class="sr-only" aria-live="polite">
  {#if decisionSummary}
    Resumen para {decisionSummary.place}: {decisionSummary.level.label}.
    {decisionSummary.action}
  {/if}
</div>

{#if decisionSummary}
  <aside
    class="decision-card"
    class:collapsed={!decisionOpen}
    aria-label={`Resumen ciudadano para decidir · ${decisionSummary.place} (${decisionSummary.regionLabel})`}
    style="border-left-color:{decisionSummary.level.color};"
  >
    {#if decisionOpen}
      <div class="decision-head">
        <div>
          <span class="decision-kicker">
            ¿Qué hago ahora? · Para {decisionSummary.place}{decisionSummary.placeKind === "default" ? " (punto por defecto)" : ""} · {decisionSummary.regionLabel} · válido {decisionSummary.when} PY
          </span>
          <strong class="decision-level" style="color:{decisionSummary.level.color};">
            {decisionSummary.level.label}
          </strong>
        </div>
        <button type="button" class="sheet-close decision-close" onclick={collapseDecision} aria-label="Contraer resumen ciudadano" title="Contraer">–</button>
      </div>
      {#if decisionSummary.drivers.length}
        <div class="decision-drivers">
          {#each decisionSummary.drivers as driver}
            <span class="decision-chip">{driver}</span>
          {/each}
        </div>
      {/if}
      <p class="decision-action">{decisionSummary.action}</p>
      <div style="display:grid;grid-template-columns:repeat(3,1fr);gap:4px;margin:4px 0 6px;">
        {#each decisionSummary.outlook as win (win.id)}
          <div style="padding:4px 6px;border-radius:6px;background:rgba(255,255,255,0.03);border:1px solid var(--border);border-top:2px solid {win.color};">
            <span class="mono-num" style="display:block;font-size:9.5px;color:var(--muted);">{win.window}</span>
            <strong style="font-size:10.5px;color:var(--text);">{win.label}</strong>
          </div>
        {/each}
      </div>
      {#if layer === "flash_flood"}
        <div class="raudal-mini" role="region" aria-label="Panel rápido de raudal">
          <div class="raudal-mini-head">
            <strong>🌊 Raudal · Asunción y Gran Asunción</strong>
            <span class="raudal-mini-update mono-num">Act. {raudalUpdatedLabel} PY</span>
          </div>
          <div class="raudal-metro-chips" role="group" aria-label="Ir a una ciudad de Gran Asunción">
            {#each RAUDAL_METRO_PLACES as place (place.id)}
              <button type="button" class="raudal-chip" onclick={() => focusRaudalPlace(place)}>
                {place.label}
              </button>
            {/each}
          </div>
          <div class="raudal-mini-grid">
            <span><b>Fuente:</b> {raudalLiveSource.label}</span>
            <span><b>Estela 90 min:</b> {raudalTrailCount} señal{raudalTrailCount === 1 ? "" : "es"}</span>
          </div>
          {#if raudalTrail.length}
            <div class="raudal-mini-list">
              <b>Señales recientes:</b>
              {#each raudalTrail.slice(0, 3) as item (item.key)}
                <span>• {item.label} · {item.value_text} · hace {item.age_min} min</span>
              {/each}
            </div>
          {/if}
          <div class="raudal-mini-list">
            <b>Últimos reportes:</b>
            {#if raudalReportsRecent.length}
              {#each raudalReportsRecent as r (r.id || `${r.timestamp_utc}-${r.locality}`)}
                <span>
                  • {r.locality || r.dept_id || "Paraguay"} · {r.severity || "reportado"}
                  {r.water_depth_cm ? ` · ${r.water_depth_cm} cm` : ""}
                  {r.impassable ? " · intransitable" : ""}
                  {r.ageMin != null ? ` · hace ${r.ageMin} min` : ""}
                </span>
              {/each}
            {:else}
              <span class="raudal-mini-muted">Sin reportes recientes de raudal.</span>
            {/if}
          </div>
          <div class="raudal-mini-list">
            <b>Puntos críticos SEN cerca:</b>
            {#if raudalSenNearby.length}
              {#each raudalSenNearby as p (p.id || p.name)}
                <button
                  type="button"
                  class="raudal-mini-link"
                  onclick={() => {
                    if (domain !== "focus_py") domain = "focus_py";
                    flyTo(p.lon, p.lat, 11.5);
                    selectPoint(p.lon, p.lat, `⚠️ Punto crítico SEN: ${p.name}`, p);
                  }}
                >
                  • {p.name} · {p.distKm.toFixed(1)} km
                </button>
              {/each}
            {:else}
              <span class="raudal-mini-muted">Cargando puntos críticos…</span>
            {/if}
          </div>
          <div class="raudal-mini-actions">
            <button type="button" class="bm-tab" onclick={() => openReportHere("raudal")}>🌊 Reportar raudal</button>
            <button type="button" class="bm-tab" onclick={() => openReportHere("sin_raudal")}>✅ Sin raudal</button>
          </div>
        </div>
      {/if}
      <p class="decision-foot">
        {decisionSummary.consensus} · Índices experimentales, no calibrados. No es aviso oficial.
        <a href="https://www.meteorologia.gov.py/avisos/" target="_blank" rel="noopener">Avisos oficiales DMH-DINAC ↗</a>
      </p>
      <details class="decision-method">
        <summary>¿Para qué región y cómo se calcula?</summary>
        <p>
          Este resumen es para <strong>{decisionSummary.place}</strong> ({decisionSummary.regionLabel}),
          no para todo el país. Se calcula con la celda de la grilla del modelo que contiene ese punto
          para la hora seleccionada (+{activeHour} h): toma el máximo de lluvia intensa, ráfagas,
          convección, granizo y raudal en índices 0–100 sin calibrar y muestra la acción preventiva
          correspondiente. {#if decisionSummary.placeKind === "default"}Como no elegiste un punto, se usa
          <strong>Asunción por defecto</strong>; tocá el mapa para consultar otra zona.{:else}Tocá otro
          punto del mapa para cambiar la zona.{/if}
        </p>
      </details>
      <div class="decision-actions">
        <button
          type="button"
          class="bm-tab decision-primary"
          onclick={() => { alertsOpen = true; void ensureFullData(); }}
        >
          <Icon name="bell" size={13} /> Avisarme para este lugar
        </button>
        <button type="button" class="bm-tab" onclick={copyShareLink}>
          <Icon name="share" size={13} /> Compartir
        </button>
        <button
          type="button"
          class="bm-tab"
          onclick={() => { layersOpen = true; }}
        >
          Capas y detalle técnico
        </button>
        <a class="bm-tab" href="/impacto/">Qué hacer</a>
      </div>
    {:else}
      <button
        type="button"
        class="decision-compact-btn"
        onclick={expandDecision}
        aria-label={`Expandir resumen ciudadano de ${decisionSummary.place} (${decisionSummary.regionLabel}): ${decisionSummary.level.label}`}
        title={`Ver resumen ciudadano · ${decisionSummary.place} (${decisionSummary.regionLabel})`}
      >
        <span class="decision-dot" style="background:{decisionSummary.level.color};" aria-hidden="true"></span>
        <strong style="color:var(--text);font-weight:600;">{decisionSummary.level.short}</strong>
        <span class="decision-chevron" aria-hidden="true">▸</span>
      </button>
    {/if}
  </aside>
{/if}

{#if drawerOpen}
  <div class="drawer-backdrop" onclick={() => (drawerOpen = false)} role="presentation"></div>
  <aside class="side-drawer" aria-label="Menú principal">
    <div class="drawer-head">
      <div style="display:flex;align-items:center;gap:9px;">
        <img
          src="/logo.jpg"
          alt=""
          style="width:34px;height:34px;border-radius:50%;object-fit:cover;flex-shrink:0;"
        />
        <div>
          <strong style="font-size:15px;">Ára Alert</strong>
          <div style="font-size:11px;color:#94a3b8;">Experimental · NO OFICIAL DMH</div>
        </div>
      </div>
      <button class="sheet-close" onclick={() => (drawerOpen = false)} aria-label="Cerrar menú">✕</button>
    </div>

    <div class="drawer-acc">
      <button
        class="drawer-acc-head"
        type="button"
        onclick={() => (tutorialOpen = !tutorialOpen)}
        aria-expanded={tutorialOpen}
      >
        <span>Tutorial rápido</span>
        <span>{tutorialOpen ? "▾" : "▸"}</span>
      </button>
      {#if tutorialOpen}
        <div class="drawer-acc-body">
          <ol class="tutorial-steps">
            <li>
              <strong>Elegí la capa.</strong> Amenaza resume el máximo de lluvia, convección,
              viento, granizo y raudal. Si está alto, abrí la capa específica para ver qué lo
              impulsa.
            </li>
            <li>
              <strong>Lluvia vs Convección.</strong> Lluvia intensa es la probabilidad de
              lluvia ≥15 mm/h (GEFS); Convección es la probabilidad de tormenta organizada.
              No son lo mismo y no equivalen a lluvia acumulada.
            </li>
            <li>
              <strong>Movete en el tiempo.</strong> La barra de horas cambia el pronóstico.
              El satélite muestra la nube actual, no el paso temporal.
            </li>
            <li>
              <strong>Tocá el mapa.</strong> Abrí el panel del punto: probabilidades,
              meteograma y acciones sugeridas.
            </li>
            <li>
              <strong>Sat.</strong> GOES-19: azul = nubes medias; amarillo/naranja =
              convección; rojo = topes fríos; puntos = rayos. La leyenda está en el panel de
              capas.
            </li>
            <li>
              <strong>Alertas.</strong> Configurá tu departamento y umbrales. En modo sombra
              no se envían avisos públicos.
            </li>
          </ol>
          <div style="display:flex;gap:6px;flex-wrap:wrap;">
            <button
              class="bm-tab"
              type="button"
              onclick={() => {
                drawerOpen = false;
                layersOpen = true;
              }}
            >
              Abrir capas
            </button>
            <button class="bm-tab" type="button" onclick={dismissTutorial}>
              Entendido
            </button>
          </div>
        </div>
      {/if}
    </div>


    <div class="drawer-acc">
      <button class="drawer-acc-head" type="button" onclick={() => (weatherExplainOpen = !weatherExplainOpen)}>
        <span>🌤 Estado del tiempo (+{activeHour}h)</span>
        <span>{weatherExplainOpen ? "▾" : "▸"}</span>
      </button>
      {#if weatherExplainOpen && drawerSummary}
        <div class="drawer-acc-body">
          <select class="drawer-select" bind:value={drawerScope} aria-label="Seleccionar alcance">
            <option value="NAT">🇵🇾 Paraguay (Nivel Nacional)</option>
            {#each PY_DEPARTMENTS as d}
              <option value={d.id}>{d.name} ({d.region})</option>
            {/each}
          </select>

          <div style="display:flex;flex-wrap:wrap;gap:4px;" aria-label="Línea de tiempo por hora">
            {#each forecastHours as fh, i}
              <button
                type="button"
                class="bm-tab"
                class:active={hourIdx === i}
                style="padding:3px 7px;font-size:11px;"
                onclick={() => (hourIdx = i)}
              >
                +{fh}h
              </button>
            {/each}
          </div>

          <div style="border-left:3px solid {drawerSummary.badgeColor};padding-left:8px;">
            <strong style="color:{drawerSummary.badgeColor};display:block;">{drawerSummary.headline}</strong>
            <span>{drawerSummary.simpleText}</span>
          </div>

          <div class="drawer-stat-row">
            <div class="drawer-stat" title="Probabilidad GEFS de lluvia ≥15 mm/h"><span>Lluvia ≥15</span><strong>{drawerSummary.rain}%</strong></div>
            <div class="drawer-stat" title="Probabilidad GEFS de ráfaga ≥70 km/h"><span>Viento ≥70</span><strong>{drawerSummary.wind}%</strong></div>
            <div class="drawer-stat" title="Índice de convección organizada; no es lluvia"><span>Convec.</span><strong>{drawerSummary.storm}%</strong></div>
            <div class="drawer-stat" title="Índice de raudal no calibrado"><span>Raudal</span><strong>{drawerSummary.raudal}%</strong></div>
          </div>
          <small class="al-impact-note">
            Lluvia = P(≥15 mm/h) · Viento = P(ráfaga ≥70 km/h) · Convección y Raudal = índices no calibrados.
          </small>

          {#if drawerScope !== "NAT"}
            <button
              class="drawer-nav-btn"
              type="button"
              onclick={() => {
                const d = PY_DEPARTMENTS.find((x) => x.id === drawerScope);
                if (d) {
                  flyTo(d.lon, d.lat, 7.2);
                  selectPoint(d.lon, d.lat, `${d.name}, Paraguay`);
                  drawerOpen = false;
                }
              }}
            >
              <span>📍 Ver {drawerSummary.title} en mapa</span>
              <span>→</span>
            </button>
          {/if}

          <button
            class="bm-tab"
            type="button"
            style="width:100%;text-align:left;font-size:11.5px;opacity:0.85;"
            onclick={() => { scienceOpen = true; drawerOpen = false; }}
          >
            📶 Modo texto 3G y detalles técnicos →
          </button>
        </div>
      {/if}
    </div>

    <div class="drawer-section">
      <div style="font-size:11px;font-weight:700;color:#94a3b8;text-transform:uppercase;letter-spacing:0.04em;">
        Alertas y reportes
      </div>
      {#if !decisionOpen}
        <button class="drawer-nav-btn" type="button" onclick={() => { expandDecision(); drawerOpen = false; }}>
          <span style="display:inline-flex;align-items:center;gap:8px;"><Icon name="alert" size={14} /> Mostrar resumen ciudadano</span>
          <span>›</span>
        </button>
      {/if}
      <button class="drawer-nav-btn" type="button" onclick={() => { void refreshMapData(true); drawerOpen = false; }}>
        <span style="display:inline-flex;align-items:center;gap:8px;"><Icon name="refresh" size={14} /> Actualizar mapa</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { nowcastOpen = true; drawerOpen = false; ensureNowcast(false); }}>
        <span style="display:inline-flex;align-items:center;gap:8px;"><Icon name="storm" size={14} /> Ahora (0–60 min)</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { alertsOpen = true; drawerOpen = false; void ensureFullData(); }}>
        <span style="display:inline-flex;align-items:center;gap:8px;"><Icon name="bell" size={14} /> Configurar alertas</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { bulletinOpen = true; drawerOpen = false; void ensureFullData(); }}>
        <span style="display:inline-flex;align-items:center;gap:8px;"><Icon name="bulletin" size={14} /> Boletín por Departamento</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { reportOpen = true; drawerOpen = false; }}>
        <span style="display:inline-flex;align-items:center;gap:8px;"><Icon name="reports" size={14} /> Reportar granizo, raudal o daño</span>
        <span>›</span>
      </button>
    </div>

    <div style="display:flex;flex-direction:column;gap:4px;flex-shrink:0;">
      <button
        type="button"
        onclick={copyShareLink}
        aria-label="Copiar el enlace de esta vista"
        style="display:flex;align-items:center;justify-content:space-between;gap:8px;width:100%;padding:10px 12px;border-radius:10px;border:1px solid {shareStatus === 'copied'
          ? 'rgba(34,197,94,0.65)'
          : shareStatus === 'error'
            ? 'rgba(239,68,68,0.65)'
            : 'rgba(148,163,184,0.3)'};background:{shareStatus === 'copied'
          ? 'rgba(34,197,94,0.16)'
          : shareStatus === 'error'
            ? 'rgba(239,68,68,0.16)'
            : 'rgba(30,41,59,0.7)'};color:#f8fafc;font-size:13px;font-weight:600;cursor:pointer;"
      >
        <span style="display:inline-flex;align-items:center;gap:7px;">
          <Icon name={shareStatus === "copied" ? "check" : shareStatus === "error" ? "alert" : "share"} size={14} />
          {shareStatus === "copied" ? "Copiado" : shareStatus === "error" ? "No se pudo copiar" : "Copiar enlace"}
        </span>
        <span aria-hidden="true" style="font-size:11px;opacity:0.75;">
          {shareStatus === "copied" ? "listo" : shareStatus === "error" ? "manual" : "URL"}
        </span>
      </button>
      <div aria-live="polite" style="font-size:11px;color:#94a3b8;line-height:1.35;">
        {shareStatus === "copied"
          ? "Enlace copiado: capa, modo, dominio y hora."
          : shareStatus === "error"
            ? "El navegador bloqueó el portapapeles. Copiá la dirección de la barra."
            : "Comparte la capa, el modo, el dominio y la hora que estás viendo."}
      </div>
    </div>

    <div class="drawer-acc">
      <button class="drawer-acc-head" type="button" onclick={() => (infoMenuOpen = !infoMenuOpen)}>
        <span>Información del sitio</span>
        <span>{infoMenuOpen ? "▾" : "▸"}</span>
      </button>
      {#if infoMenuOpen}
        <ul style="list-style:none;margin:0;padding:0 10px 10px;display:flex;flex-direction:column;gap:4px;">
          {#each [
            ["/sobre/", "Acerca de Ára Alert"],
            ["/metodologia/", "Metodología científica"],
            ["/comparativa/", "Comparativa regional"],
            ["/verificacion/", "Verificación (Shadow Mode)"],
            ["/impacto/", "Qué hacer ante tormentas"],
            ["/faq/", "Preguntas frecuentes (FAQ)"],
            ["/datos/", "Datos y fuentes abiertas"],
            ["/calibracion/", "Calibración de raudal"],
            ["/estado/", "Estado del sistema"],
            ["/agentes/", "Agentes y APIs"],
            ["/privacidad/", "Privacidad (Ley 7593/2025)"],
          ] as [href, label]}
            <li>
              <a
                {href}
                style="display:block;padding:6px 8px;border-radius:7px;color:#cbd5e1;text-decoration:none;font-size:12.5px;background:rgba(30,41,59,0.45);"
              >
                {label}
              </a>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
    <div style="font-size:11px;color:#f59e0b;font-weight:700;padding:0 4px;">NO OFICIAL DMH-DINAC</div>
  </aside>
{/if}

{#snippet mapActions()}
  <button
    type="button"
    class="rail-btn report-fab"
    class:active={reportOpen}
    class:sheet-open={sheetOpen}
    onclick={() => (reportOpen = true)}
    aria-label="Reportar granizo, raudal, viento o daño — reporte ciudadano"
    data-tip-title="Reporte ciudadano"
    data-tip-desc="Informá granizo, raudal, viento fuerte o daños en tu zona. Se revisa antes de publicar."
  >
    <span class="ico"><Icon name="reports" size={16} /></span><span class="lbl">Reportar</span>
  </button>

  <button
    type="button"
    class="rail-btn locate-fab"
    class:busy={locating}
    class:sheet-open={sheetOpen}
    onclick={locateUser}
    aria-label="Ubicar mi ubicación exacta"
    data-tip-title="Mi ubicación"
    data-tip-desc="Céntrá el mapa en tu zona y mirá el pronóstico del punto más cercano."
  >
    <span class="ico">
      {#if locating}
        <span class="locate-spinner" aria-hidden="true"></span>
      {:else}
        <Icon name="locate" size={16} />
      {/if}
    </span><span class="lbl">Ubicar</span>
  </button>

  <button
    type="button"
    class="rail-btn assistant-fab"
    class:active={assistantOpen}
    onclick={() => (assistantOpen = !assistantOpen)}
    aria-label="Asistente: preguntas frecuentes e interpretación del punto y hora activos"
    data-tip-title="Asistente Ára Alert"
    data-tip-desc="Cómo leer el mapa y qué indican el punto y la hora activos (experimental)."
    aria-expanded={assistantOpen}
  >
    <span class="ico"><Icon name="assistant" size={16} /></span><span class="lbl">Asistente</span>
  </button>

  <button
    type="button"
    class="rail-btn legend-fab"
    class:active={legendOpen}
    onclick={() => (legendOpen = !legendOpen)}
    aria-label="¿Qué significan los símbolos del mapa?"
    data-tip-title="Símbolos del mapa"
    data-tip-desc="Leyenda de pines, tormentas, niveles de río, rayos y anillos de capa activa."
    aria-expanded={legendOpen}
  >
    <span class="ico"><Icon name="help" size={16} /></span><span class="lbl">Símbolos</span>
  </button>
{/snippet}

<LayerDrawer
  bind:layersOpen
  {domain}
  bind:layer
  bind:showFullField
  bind:raudalPointsVisible
  bind:windMode
  bind:rainMode
  bind:stormMode
  bind:raudalMode
  bind:particlesEnabled
  {satVisible}
  {satAvailable}
  {satGlmAvailable}
  {satIrVersion}
  {satFrames}
  bind:satFrameIdx
  {satCadenceMin}
  {satPlaying}
  {satSpeedMs}
  bind:satOpacity
  {goesMotion}
  onToggleSatPlay={toggleSatPlay}
  onStopSatPlay={stopSatPlay}
  onSetSatSpeed={setSatSpeed}
  onJumpSatLatest={jumpSatLatest}
  {stationsVisible}
  bind:reportsVisible
  bind:aedesVisible
  bind:hydroVisible
  aedesAvailable={Boolean(weathernextData?.departments?.length)}
  hydroAvailable={Boolean(hydroData?.gauges?.length)}
  reportsCount={recentReports.length}
  {sheetOpen}
  actions={mapActions}
  fabOpen={fabMenuOpen}
  onSwitchDomain={switchDomain}
  onToggleSatellite={toggleSatellite}
  onToggleStations={toggleStations}
  onToggleReports={() => (reportsVisible = !reportsVisible)}
/>



<LocationSearch
  bind:searchExpanded
  bind:searchQuery
  {remoteHits}
  {localSearchHits}
  onRunSearch={runRemoteSearch}
  onJump={jumpToPlace}
  onClearRemote={() => (remoteHits = [])}
/>

<button
  type="button"
  class="fab-toggle"
  class:open={fabMenuOpen}
  onclick={() => (fabMenuOpen = !fabMenuOpen)}
  aria-expanded={fabMenuOpen}
  aria-label="Más acciones: reportar, mi ubicación, asistente, símbolos"
>{fabMenuOpen ? "×" : "+"}</button>

<SymbolLegend bind:open={legendOpen} {hydroVisible} {satVisible} />

{#if mvpData && mapHintOpen && !sheetOpen && !drawerOpen}
  <div
    class="map-hint-pill"
    role="status"
    style="position:fixed;left:50%;bottom:calc(126px + var(--safe-bottom));transform:translateX(-50%);z-index:14;display:flex;align-items:center;gap:8px;padding:6px 12px;border-radius:999px;background:rgba(11,15,23,0.88);border:1px solid rgba(56,189,248,0.35);color:#e2e8f0;font-size:12px;box-shadow:0 6px 20px rgba(0,0,0,0.45);max-width:calc(100vw - 24px);white-space:nowrap;"
  >
    <span style="overflow:hidden;text-overflow:ellipsis;">👆 Tocá cualquier punto del mapa para ver el detalle</span>
    <button
      type="button"
      onclick={dismissMapHint}
      aria-label="Cerrar sugerencia"
      style="border:0;background:transparent;color:#94a3b8;cursor:pointer;font-size:13px;padding:0 2px;line-height:1;"
    >
      ✕
    </button>
  </div>
{/if}

<section class="sheet" class:open={sheetOpen} aria-live="polite">
  {#if pickedPoint && currentPick}
    <div class="sheet-head">
      <div>
        <div class="sheet-title">{pickedPoint.label}</div>
        <div class="sheet-sub">
          {pickedPoint.station
            ? `${pickedPoint.station.status} · `
            : `${pickedPoint.lat.toFixed(2)}°, ${pickedPoint.lon.toFixed(2)}° · `}
          Paso +{activeHour}h · {formatAsuncionDateTime(effectiveForecastBaseUtc(mvpData?.meta, nowTick), activeHour)} PY
        </div>
      </div>
      <button class="sheet-close" onclick={() => (sheetOpen = false)} aria-label="Cerrar panel">✕</button>
    </div>

    <div style="display:flex;gap:6px;flex-wrap:wrap;margin:2px 0 10px;">
      <button class="bm-tab" type="button" style="display:inline-flex;align-items:center;gap:5px;" onclick={savePickedPlace}>
        <Icon name="star" size={13} /> Guardar lugar
      </button>
      <button class="bm-tab" type="button" style="display:inline-flex;align-items:center;gap:5px;" onclick={() => openReportHere(layer === "flash_flood" ? "raudal" : null)}>
        {#if layer === "flash_flood"}<Icon name="flood" size={13} /> Reportar raudal aquí{:else}<Icon name="camera" size={13} /> Reportar aquí{/if}
      </button>
      {#if layer === "flash_flood"}
        <button class="bm-tab" type="button" style="display:inline-flex;align-items:center;gap:5px;" onclick={() => openReportHere("sin_raudal")}>
          <Icon name="check" size={13} /> Sin raudal / transitable
        </button>
      {/if}
      <button class="bm-tab" type="button" style="display:inline-flex;align-items:center;gap:5px;" onclick={() => { alertsOpen = true; void ensureFullData(); }}>
        <Icon name="bell" size={13} /> Alertas
      </button>
      <button class="bm-tab" type="button" style="display:inline-flex;align-items:center;gap:5px;" onclick={copyWhatsApp}>
        <Icon name="whatsapp" size={13} /> WhatsApp
      </button>
    </div>
    {#if saveStatus}
      <small class="sheet-note" style="display:block;color:#86efac;margin-bottom:8px;">{saveStatus}</small>
    {/if}

    {#if peakPick && !isDemoData}
      {@const peakTime = formatAsuncionTime(effectiveForecastBaseUtc(mvpData?.meta, nowTick), peakPick.h)}
      {@const peakCause = [
        ["tormenta eléctrica", peakPick.storm || 0],
        ["lluvia fuerte", peakPick.rain || 0],
        ["viento fuerte", peakPick.wind_gust || 0],
        ["granizo", peakPick.hail_proxy || 0],
        ["raudal", peakPick.flash_flood || 0],
      ].sort((a, b) => b[1] - a[1])[0][0]}
      {@const peakLevel = peakPick.threat >= 0.75 ? "muy alto" : peakPick.threat >= 0.55 ? "alto" : peakPick.threat >= 0.30 ? "moderado" : "bajo"}
      <div class="sheet-note" style="border-left:3px solid {severityColor(peakPick.threat)};">
        <strong>Momento más complicado:</strong>
        cerca de las <strong>{peakTime} PY</strong> (en {peakPick.h} h) · riesgo <strong>{peakLevel}</strong> por {peakCause}.
      </div>
    {/if}

    {#if isDemoData}
      <DataStateNote
        kind="demo"
        title="Datos de demostración — no usar como pronóstico"
        detail="No hay GFS live para este punto: los porcentajes serían relleno, así que no mostramos lluvia, tormenta, viento, granizo ni raudal como si fueran ceros reales."
      />
    {/if}

    {#if !isDemoData && nowcastAtPoint.length}
      <section class="al-impact" aria-label="Nowcast de corto plazo en el punto">
        <div class="al-prev-tag">⏱ Ahora (0–60 min) · ensamble de movimiento</div>
        <div class="drawer-stat-row">
          {#each nowcastAtPoint as row}
            <div class="drawer-stat">
              <span>+{row.lead} min</span>
              <strong>{row.pCold == null ? "N/D" : `${Math.round(row.pCold * 100)}%`}</strong>
            </div>
          {/each}
        </div>
        <small class="al-impact-note">
          Probabilidad de nube fría (BT C13 ≤ −35 °C). Experimental, no calibrada; no emite avisos.
          {#if nowcastMotionSummary} {nowcastMotionSummary}{/if}
        </small>
        <button
          class="bm-tab"
          type="button"
          style="margin-top:6px;"
          onclick={() => { nowcastOpen = true; ensureNowcast(false); }}
        >
          Ver detalle →
        </button>
      </section>
    {:else if nowcastPending}
      <DataStateNote
        kind="pending"
        title={nowcastLoading ? "Cargando nowcast 0–60 min" : "Nowcast 0–60 min pendiente"}
        detail={nowcastLoading
          ? "Consultando el ensamble de corto plazo para este punto."
          : "El servidor todavía no publica los artefactos del ensamble 0–60 min; esta tarjeta no se muestra hasta que existan."}
      />
    {/if}

    {#if !isDemoData}
      {#if watchWarning}
        <div class="ww-banner" style="border-left: 3px solid {watchWarning.color}">
          <strong style="color:{watchWarning.color}">{watchWarning.badge}</strong>
          <span>{watchWarning.action}</span>
          <small style="opacity:0.8;display:block;margin-top:2px;">
            Evidencia: {mvpData?.meta?.data_mode?.startsWith("live") ? "GFS 0.25 + GOES-19 + Estaciones" : "Grilla base"} · Experimental NO OFICIAL DMH
          </small>
        </div>
      {:else if currentPick}
        <div class="ww-banner" style="border-left: 3px solid #22c55e">
          <strong style="color:#22c55e">🟢 SIN AMENAZA SIGNIFICATIVA (+{activeHour}h)</strong>
          <span>Monitoreo continuo activo para esta zona. Sin señales de ráfagas o raudal sobre umbral.</span>
          <small style="opacity:0.8;display:block;margin-top:2px;">
            Fuentes: {mvpData?.meta?.data_mode?.startsWith("live") ? "GFS 0.25 + GOES-19" : "Base"} · NO OFICIAL DMH
          </small>
        </div>
      {/if}

      <div class="hazard-matrix">
        {#each [["rain", "Lluvia ≥15"], ["storm", "Convec."], ["wind_gust", "Viento ≥70"], ["hail_proxy", "Granizo*"], ["flash_flood", "Raudal"]] as [k, lbl]}
          {@const pct = Math.round(currentPick[k] * 100)}
          {@const col = severityColor(currentPick[k])}
          <div class="hm-cell" style="border-top: 2px solid {col}">
            <span class="hm-k">{lbl}</span>
            <span class="hm-v" style="color: {col}">{pct}%</span>
          </div>
        {/each}
      </div>

      {#if currentPick?.raudal && (layer === "flash_flood" || currentPick.raudal.source === "observed_station")}
        {@const rb = currentPick.raudal}
        {@const sourceLabel = rb.source === "observed_station" ? "Observado por estación" : rb.source === "model_forecast" ? "Pronóstico / modelo" : "Sin señal"}
        {@const sourceColor = rb.source === "observed_station" ? "#f97316" : rb.source === "model_forecast" ? "#5b9bd5" : "#22c55e"}
        <div class="raudal-why" style="border-left-color:{sourceColor}">
          <div class="raudal-why-head">
            <strong>¿Por qué este riesgo de raudal?</strong>
            <span class="raudal-source" style="border-color:{sourceColor};color:{sourceColor}">{sourceLabel}</span>
          </div>
          <p>{rb.summary}</p>
          {#if rb.observed}
            <div class="raudal-why-factors">
              <span>Estación: {rb.observed.name || rb.observed.station_id} ({rb.observed.distance_km} km)</span>
              <span>10 min: {rb.observed.precip_mm_10m} mm ≈ {rb.observed.rate_mm_h} mm/h</span>
              <span>24 h: {rb.observed.rain_24h_mm != null ? `${rb.observed.rain_24h_mm} mm` : "—"}</span>
              <span>Potencial: {rb.observed.potential_pct}% · peso espacial {rb.observed.spatial_weight}</span>
            </div>
          {/if}
          <div class="raudal-why-factors">
            <span>Lluvia estimada: {rb.factors.rain_mm_h != null ? `${Number(rb.factors.rain_mm_h).toFixed(1)} mm/h` : "—"}</span>
            <span>Índice lluvia: {rb.factors.rain_index_pct}%</span>
            <span>CAPE: {rb.factors.cape_jkg != null ? `${Math.round(rb.factors.cape_jkg)} J/kg` : "—"}</span>
            <span>Susceptibilidad: {rb.factors.static_susceptibility != null ? `${Math.round(rb.factors.static_susceptibility * 100)}%` : "gaussiana"}</span>
            <span>Peso urbano: {Math.round(rb.factors.urban_weight * 100)}%</span>
          </div>
          <button class="bm-tab" type="button" style="margin-top:4px;" onclick={() => openReportHere("raudal")}>🌊 Reportar raudal en este punto</button>
        </div>
      {/if}

      {#if nearbyStationHit}
        {@const st = nearbyStationHit.station}
        <div class="sheet-note">
          <strong>Estación cercana ({Math.round(nearbyStationHit.distKm)} km):</strong>
          {st.name || st.id}
          {st.temp_c != null ? ` · ${st.temp_c}°C` : ""}
          {st.wind_kmh != null ? ` · Viento ${st.wind_kmh} km/h` : ""}
          {st.precip_mm != null ? ` · Lluvia ${st.precip_mm} mm` : ""}
          {st.qnh_hpa != null ? ` · QNH ${st.qnh_hpa} hPa` : ""}
        </div>
      {/if}

      {#if nearbyReportHits.length}
        {@const impassableCount = nearbyReportHits.filter((x) => x.report?.impassable).length}
        <div class="sheet-note">
          <strong>Reportes cercanos (&lt;15 km):</strong>
          {nearbyReportHits.length} {nearbyReportHits.length === 1 ? "reporte ciudadano" : "reportes ciudadanos"}
          (más cercano: {nearbyReportHits[0].report.hazard} a {Math.max(1, Math.round(nearbyReportHits[0].distKm))} km)
          {impassableCount > 0 ? ` · ⚠ ${impassableCount} con paso intransitable` : ""}.
        </div>
      {/if}

      {#if pickedPoint.station?.edge_id}
        <details class="sheet-note">
          <summary style="cursor:pointer;font-weight:700;color:#e2e8f0;">Ver datos técnicos y diagnóstico hidráulico</summary>
          <div style="margin-top:6px;">
          <strong>Tramo piloto Mburicaó:</strong>
          población {Math.round(Number(pickedPoint.station.population) || 0)} ·
          CN {pickedPoint.station.cn ?? "—"} (ajustado {pickedPoint.station.cn_ajustado ?? "—"}) ·
          API5 {pickedPoint.station.api5_mm ?? "sin historial"} mm
          ({pickedPoint.station.api5_source || pickedPoint.station.api5_status || "sin dato"}
          {pickedPoint.station.api5_hours != null ? `· ${pickedPoint.station.api5_hours} h` : ""}) ·
          estaciones {pickedPoint.station.stations_used ?? 0} ·
          HAND {pickedPoint.station.hand_m ?? "—"} m ·
          TWI {pickedPoint.station.twi ?? "—"} ·
          escuelas {pickedPoint.station.schools ?? 0}, salud {pickedPoint.station.health ?? 0},
          subestaciones {pickedPoint.station.substations ?? 0}.
          Riesgo dinámico actual: {pickedPoint.station.dynamic_risk ?? 0}% ({pickedPoint.station.dynamic_source || "sin dato"}).
          Lluvia efectiva {pickedPoint.station.effective_rain_mm_h ?? 0} mm/h
          (DMH {pickedPoint.station.observed_rain_mm_h ?? 0} mm/h · nowcast {pickedPoint.station.nowcast_p_cold ?? 0}%).
          h {pickedPoint.station.depth_m ?? 0} m · v {pickedPoint.station.velocity_ms ?? 0} m/s ·
          h×v {pickedPoint.station.hv ?? 0} m²/s.
          </div>
        </details>
      {/if}

      {#if pickedPoint.station?.hazard}
        <div class="sheet-note">
          <strong>Reporte ciudadano:</strong> {pickedPoint.station.hazard} ·
          {pickedPoint.station.locality || pickedPoint.station.dept_id || ""} ·
          {pickedPoint.station.severity || "sin severidad"}
          {pickedPoint.station.water_depth_cm != null ? ` · ${pickedPoint.station.water_depth_cm} cm` : ""}
          {pickedPoint.station.impassable ? " · paso intransitable" : ""}.
        </div>
      {/if}

      <div class="meteogram-box">
        <div class="meteogram-title">
          <span>
            {currentPick.qnh != null ? `GFS Real: QNH ${currentPick.qnh.toFixed(1)} hPa` : "Meteograma"}
            {currentPick.rainMmh != null ? ` · ${currentPick.rainMmh.toFixed(1)} mm/h` : ""}
            {currentPick.gustKmh != null ? ` · ${currentPick.gustKmh.toFixed(0)} km/h` : ""}
          </span>
          <span>{LAYER_META[layer].full}</span>
        </div>
        <div class="mono-num" style="display:flex;flex-wrap:wrap;gap:6px 10px;font-size:10.5px;color:var(--muted);margin-bottom:6px;padding:4px 7px;border-radius:7px;background:rgba(255,255,255,0.03);border:1px solid var(--border);">
          <span>CAPE: <strong style="color:var(--text);">{currentPick.cape != null ? `${Math.round(currentPick.cape)} J/kg` : "—"}</strong></span>
          <span>SALLJ 850: <strong style="color:var(--text);">{currentPick.salljKmh != null ? `${Math.round(currentPick.salljKmh)} km/h` : "—"}</strong></span>
          {#if peakPick}
            <span>Pico 24h: <strong style="color:var(--text);">{Math.round(peakPick.threat * 100)}% (+{peakPick.h}h)</strong></span>
          {/if}
        </div>
        <div class="bm-tabs" style="margin-bottom:5px;" role="tablist" aria-label="Serie del meteograma">
          <button class="bm-tab" class:active={meteogramTab === "threat"} type="button" onclick={() => (meteogramTab = "threat")}>Amenaza</button>
          <button class="bm-tab" class:active={meteogramTab === "rain"} type="button" onclick={() => (meteogramTab = "rain")}>Lluvia</button>
          <button class="bm-tab" class:active={meteogramTab === "wind"} type="button" onclick={() => (meteogramTab = "wind")}>Viento</button>
        </div>
        <svg viewBox="0 0 320 72" width="100%" height="72">
          {#each svgPoints as p, idx}
            <rect
              x={(p.x - p.barW / 2).toFixed(1)}
              y={p.y.toFixed(1)}
              width={p.barW.toFixed(1)}
              height={p.barH.toFixed(1)}
              rx="2.5"
              fill={severityColor(p.val)}
              opacity={idx === hourIdx ? 0.95 : 0.45}
              role="button"
              tabindex="0"
              aria-label={`Ver pronóstico +${p.h}h (${p.displayLabel})`}
              onclick={() => { hourIdx = idx; followNow = false; }}
              onkeydown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  hourIdx = idx;
                  followNow = false;
                }
              }}
              style="cursor:pointer;"
            >
              <title>+{p.h}h · {p.displayLabel}</title>
            </rect>
            {#if idx === 0 || idx === svgPoints.length - 1 || idx % 4 === 0}
              <text
                x={p.x.toFixed(1)}
                y="70"
                text-anchor={idx === 0 ? "start" : idx === svgPoints.length - 1 ? "end" : "middle"}
                fill={idx === hourIdx ? "#f8fafc" : "#94a3b8"}
                font-size="8"
                font-weight={idx === hourIdx ? 700 : 400}
              >{idx === 0 ? "Ahora" : `+${p.h}h`}</text>
            {/if}
          {/each}
          {#if svgPoints.length}
            {#if svgPoints.every((p) => p.yQnh != null)}
              <polyline
                fill="none"
                stroke="#5b9bd5"
                stroke-width="1.3"
                stroke-dasharray="3 2"
                points={svgPoints.map((p) => `${p.x.toFixed(1)},${p.yQnh.toFixed(1)}`).join(" ")}
                opacity="0.9"
              />
            {/if}
            <polyline
              fill="none"
              stroke="#ffffff"
              stroke-width="1.6"
              points={svgPoints.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ")}
              opacity="0.85"
            />
            <circle
              cx={svgPoints[hourIdx].x.toFixed(1)}
              cy={svgPoints[hourIdx].y.toFixed(1)}
              r="4"
              fill="#fff"
              stroke="#e53935"
              stroke-width="2"
            />
          {/if}
        </svg>
        <div class="tracks-4">
          <div><span>🌧 Lluvia</span><strong>{currentPick.rainMmh != null ? `${currentPick.rainMmh.toFixed(1)} mm/h` : "N/D"}</strong></div>
          <div><span>💨 Ráfaga / 850hPa</span><strong>{currentPick.gustKmh != null ? `${currentPick.gustKmh.toFixed(0)} km/h` : "N/D"}{currentPick.salljKmh != null ? ` / ${currentPick.salljKmh.toFixed(0)}` : ""}</strong></div>
          <div><span>⛈ CAPE</span><strong>{currentPick.cape != null ? `${Math.round(currentPick.cape)} J/kg` : "N/D"}</strong></div>
          <div><span>🧭 QNH</span><strong>{currentPick.qnh != null ? `${currentPick.qnh.toFixed(1)} hPa` : "N/D"}</strong></div>
        </div>
      </div>
    {/if}

    {#if pickedPoint.station?.source === "DMH_EMA" || pickedPoint.station?.source === "METAR"}
      <div class="sheet-note">
        En vivo ({pickedPoint.station.source} · {pickedPoint.station.obs_local}):
        {pickedPoint.station.temp_c != null ? ` ${pickedPoint.station.temp_c}°C` : ""}
        {pickedPoint.station.qnh_hpa != null ? ` · QNH ${pickedPoint.station.qnh_hpa} hPa` : ""}
        {pickedPoint.station.wind_kmh != null ? ` · Viento ${pickedPoint.station.wind_kmh} km/h` : ""}
        {pickedPoint.station.precip_mm != null ? ` · Lluvia ${pickedPoint.station.precip_mm} mm` : ""}
        {pickedPoint.station.wx ? ` · Fenómeno: ${pickedPoint.station.wx}` : ""}
        . NO OFICIAL DMH-DINAC.
      </div>
    {:else if pickedPoint.station?.peak_gust_kmh}
      <div class="sheet-note">
        Caso 2026-12-08 ({pickedPoint.station.id}): ráfaga pico {pickedPoint.station.peak_gust_kmh} km/h{pickedPoint.station.min_qnh_hpa ? `, QNH mín ${pickedPoint.station.min_qnh_hpa} hPa (${pickedPoint.station.delta_p_hpa_h} hPa/h)` : ""}. Experimental · No oficial DMH-DINAC.
      </div>
    {/if}
  {/if}
</section>

{#if bulletinOpen}
  {#await import("./lib/BulletinModal.svelte")}
    <div class="sheet-note" role="status">Cargando boletín…</div>
  {:then { default: BulletinModal }}
    <BulletinModal
      open={bulletinOpen}
      mvpData={fullData || mvpData}
      {sources}
      activeHourIdx={hourIdx}
      onClose={() => (bulletinOpen = false)}
      onSelectDepartment={handleSelectDepartment}
      onSelectHourIdx={(idx) => {
        hourIdx = idx;
        followNow = false;
      }}
    />
  {:catch}
    <div class="sheet-note" role="alert">No se pudo cargar el boletín (el sitio pudo actualizarse). <button class="bm-tab" type="button" onclick={() => location.reload()}>Recargar</button></div>
  {/await}
{/if}

{#if alertsOpen}
  {#await import("./lib/AlertsModal.svelte")}
    <div class="sheet-note" role="status">Cargando alertas…</div>
  {:then { default: AlertsModal }}
    <AlertsModal
      open={alertsOpen}
      mvpData={fullData || mvpData}
      onClose={() => (alertsOpen = false)}
    />
  {:catch}
    <div class="sheet-note" role="alert">No se pudo cargar el panel de alertas. <button class="bm-tab" type="button" onclick={() => location.reload()}>Recargar</button></div>
  {/await}
{/if}

{#if reportOpen}
  {#await import("./lib/ReportModal.svelte")}
    <div class="sheet-note" role="status">Cargando formulario…</div>
  {:then { default: ReportModal }}
    <ReportModal
      open={reportOpen}
      initialDept={pickedPoint ? nearestDepartment(pickedPoint.lon, pickedPoint.lat).id : null}
      initialNote={pickedPoint ? `Reporte desde ${pickedPoint.label}` : ""}
      initialCoords={pickedPoint
        ? { lat: Math.round(pickedPoint.lat * 100) / 100, lon: Math.round(pickedPoint.lon * 100) / 100 }
        : null}
      initialHazard={reportInitialHazard}
      onClose={() => { reportOpen = false; reportInitialHazard = null; }}
    />
  {:catch}
    <div class="sheet-note" role="alert">No se pudo cargar el formulario de reporte. <button class="bm-tab" type="button" onclick={() => location.reload()}>Recargar</button></div>
  {/await}
{/if}

{#if scienceOpen}
  {#await import("./lib/ScienceModal.svelte")}
    <div class="sheet-note" role="status">Cargando verificación…</div>
  {:then { default: ScienceModal }}
    <ScienceModal
      open={scienceOpen}
      {mvpData}
      {activeHour}
      onClose={() => (scienceOpen = false)}
    />
  {:catch}
    <div class="sheet-note" role="alert">No se pudo cargar el panel de verificación. <button class="bm-tab" type="button" onclick={() => location.reload()}>Recargar</button></div>
  {/await}
{/if}

{#if nowcastOpen}
  {#await import("./lib/NowcastNow.svelte")}
    <div class="sheet-note" role="status">Cargando nowcast…</div>
  {:then { default: NowcastNow }}
    <NowcastNow
      open={nowcastOpen}
      det={nowcastDet}
      ens={nowcastEns}
      point={nowcastPoint}
      onClose={() => (nowcastOpen = false)}
    />
  {:catch}
    <div class="sheet-note" role="alert">No se pudo cargar el panel de nowcast. <button class="bm-tab" type="button" onclick={() => location.reload()}>Recargar</button></div>
  {/await}
{/if}

{#if hydroVisible || aedesVisible}
  <div class="ext-bar-wrap" role="region" aria-label="Controles de capa extendida">
    {#if hydroVisible}
      <div class="ext-timeline-pill">
        <button type="button" class="ext-play-btn" onclick={toggleHydroPlay} aria-label="Reproducir o pausar días del río">
          {hydroPlaying ? "⏸" : "▶"}
        </button>
        <span class="ext-day-tag">
          🌊 Ríos: {hydroDayOffset === 0 ? "Hoy" : hydroDayOffset > 0 ? `+${hydroDayOffset}d` : `${hydroDayOffset}d`}
        </span>
        <input
          type="range"
          min="-15"
          max="6"
          step="1"
          bind:value={hydroDayOffset}
          aria-label="Selector de días de caudal (-15 a +6 días)"
        />
        <button type="button" class="ext-hoy-btn" onclick={() => (hydroDayOffset = 0)}>Hoy</button>
      </div>
    {/if}
    {#if aedesVisible}
      <div class="ext-aedes-legend">
        <span>🦟 Vector (7–14d):</span>
        <i style="background:#f59e0b"></i> Eclosión
        <i style="background:#38bdf8"></i> Lavado
        <i style="background:#334155"></i> Baja presión
      </div>
    {/if}
  </div>
{/if}

<ExtendedInspectCard
  hydroGauge={selectedHydroGauge}
  aedesDept={selectedAedesDept}
  {hydroDayOffset}
  onClose={() => {
    selectedHydroGauge = null;
    selectedAedesDept = null;
  }}
/>

<TimelineBar
  {mvpData}
  {layer}
  {forecastHours}
  bind:hourIdx
  {isPlaying}
  {layersOpen}
  {sheetOpen}
  severitySeries={hourSeverity}
  {dataBadge}
  {nowcastLeads}
  bind:windMode
  bind:rainMode
  bind:stormMode
  bind:raudalMode
  nowcastStatus={nowcastStatus}
  onRequestNowcast={() => ensureNowcast(true)}
  bind:minuteMode
  bind:minuteIdx
  {followNow}
  {nowTick}
  {dataStatus}
  onOpenStatus={() => (drawerOpen = true)}
  onManualHour={() => (followNow = false)}
  onSnapToNow={() => {
    followNow = true;
    applyClosestLead();
  }}
  onTogglePlay={togglePlay}
  onOpenNowcast={() => (nowcastOpen = true)}
/>

{#if !STATIC_MODE}
  <AssistantWidget
    bind:open={assistantOpen}
    {pickedPoint}
    {activeSavedDept}
    {activeHour}
    {layer}
  />
{/if}
