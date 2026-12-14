<script>
  import { onMount, onDestroy } from "svelte";
  import {
    LAYER_META,
    classifyWatchWarning,
    compassDirection,
    effectiveForecastBaseUtc,
    getBestGridForPoint,
    getRenderGridForDomain,
    formatAsuncionDateTime,
    formatUtcCycle,
    nearbyReports,
    nearestStation,
    severityColor,
    sampleGridValue,
    samplePhysicalValue,
    samplePhysicalValueOptional,
  } from "./lib/geo.js";
  import DataStateNote from "./lib/DataStateNote.svelte";
  import TimelineBar from "./lib/TimelineBar.svelte";
  import LocationSearch from "./lib/LocationSearch.svelte";
  import LayerDrawer from "./lib/LayerDrawer.svelte";
  import MapCanvas from "./lib/MapCanvas.svelte";
  import { PY_DEPARTMENTS, PY_DISTRICTS } from "./lib/departments.js";
  import {
    activePlace,
    listPlaces,
    migrateLegacyPlaces,
    nearestDepartment,
    savePlace,
  } from "./lib/savedPlaces.js";
  import { STATIC_MODE } from "./lib/mode.js";
  import { readViewState, writeViewState } from "./lib/urlState.js";

  let playTimer = null;
  let reportsTimer = null;
  let stationsTimer = null;
  let nowcastTimer = null;
  let nwpTimer = null;
  let followTimer = null;
  let recentReports = $state([]);

  // Svelte 5 Runes reactive state
  let mvpData = $state(null);
  let sources = $state([]);
  let liveSnapshot = $state(null);
  let domain = $state(readViewState().domain ?? "macro_sa");
  let layer = $state("threat");
  let hourIdx = $state(0);
  let followNow = $state(true);
  let nowTick = $state(Date.now());
  let isPlaying = $state(false);
  let particlesEnabled = $state(true);
  let stationsVisible = $state(false);
  let reportsVisible = $state(true);
  let places = $state([]);
  let activeSaved = $state(null);
  let saveStatus = $state("");
  let satVisible = $state(false);
  let satIrAvailable = $state(false);
  let satIrVersion = $state("");
  let satGlmAvailable = $state(false);
  let satAvailable = $derived(satIrAvailable || satGlmAvailable);
  let showFullField = $state(false);
  let glmMeta = $state(null);
  let pickedPoint = $state(null); // { lon, lat, label, station }
  let sheetOpen = $state(false);
  let bulletinOpen = $state(false);
  let alertsOpen = $state(false);
  let reportOpen = $state(false);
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

  // Camera command for MapCanvas. Every flyTo replaces the object so the
  // component can react to the monotonically increasing tick.
  let mapView = $state({ lon: -59.0, lat: -21.0, zoom: 2.7, tick: 0 });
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
    const pct = Math.round(
      Math.max(
        ...["rain", "storm", "wind_gust", "hail_proxy", "flash_flood"].map((key) =>
          sampleGridValue(frame[key], grid, activeSavedDept.lon, activeSavedDept.lat),
        ),
      ) * 100,
    );
    const label =
      pct >= 75 ? "riesgo alto" : pct >= 50 ? "riesgo medio" : pct >= 30 ? "vigilar" : "sin amenaza";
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
    // A scrubbed/manual hour is explicit and is shared as `h`.
    writeViewState({ layer, mode: activeMode, domain, h: followNow ? null : activeHour });
  });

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

      const [detResult, ensResult] = await Promise.allSettled([
        wantDet ? fetch("/api/nowcast/deterministic") : Promise.resolve(null),
        wantEns ? fetch("/api/nowcast/ensemble") : Promise.resolve(null),
      ]);
      if (!wantDet) nowcastDet = null;
      if (!wantEns) nowcastEns = null;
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

  async function refreshMapData() {
    if (refreshing) return;
    refreshing = true;
    nowTick = Date.now();
    try {
      if (!STATIC_MODE) {
        const [mvpRes, liveRes, repRes] = await Promise.allSettled([
          fetch("/api/mvp_hourly.json", { cache: "no-store" }),
          fetch("/api/stations/live", { cache: "no-store" }),
          fetch("/api/reports", { cache: "no-store" }),
        ]);
        if (mvpRes.status === "fulfilled" && mvpRes.value?.ok) {
          const payload = await mvpRes.value.json();
          if (payload?.meta) {
            mvpData = payload;
            if (followNow && !isPlaying && !minuteMode) hourIdx = closestLeadIndex(payload);
          }
        }
        if (liveRes.status === "fulfilled" && liveRes.value?.ok) {
          liveSnapshot = await liveRes.value.json();
        }
        if (repRes.status === "fulfilled" && repRes.value?.ok) {
          recentReports = await repRes.value.json();
        }
        await loadNowcast();
      } else {
        const res = await fetch(`./data/mvp_hourly.json?t=${Date.now()}`, { cache: "no-store" });
        if (res.ok) mvpData = await res.json();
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
    const base = mvpData?.meta?.generated_utc || "";
    const t0 = base ? new Date(base).getTime() : NaN;
    const ageMin = Number.isNaN(t0)
      ? null
      : Math.max(0, Math.round((nowTick - t0) / 60000));
    const age =
      ageMin == null
        ? ""
        : ageMin < 60
          ? `${ageMin} min`
          : `${Math.floor(ageMin / 60)} h ${ageMin % 60} min`;
    const cycleHour = base.length >= 13 ? `${base.slice(11, 13)}Z` : "";
    const label = live
      ? `GFS ${cycleHour}`.trim()
      : mode === "demo_fallback"
        ? "DEMO"
        : "datos";
    return { live, label, age };
  });

  const drawerSummary = $derived.by(() => {
    if (!mvpData) return null;
    const sampleDept = (d) => {
      const { grid, frame } = getBestGridForPoint(mvpData, activeHour, d.lon, d.lat);
      return {
        name: d.name,
        rain: Math.round(sampleGridValue(frame.rain, grid, d.lon, d.lat) * 100),
        wind: Math.round(sampleGridValue(frame.wind_gust, grid, d.lon, d.lat) * 100),
        raudal: Math.round(sampleGridValue(frame.flash_flood, grid, d.lon, d.lat) * 100),
      };
    };

    let rain = 0;
    let wind = 0;
    let raudal = 0;
    let title = "Paraguay (Nivel Nacional)";
    let peakDept = "";

    if (drawerScope === "NAT") {
      for (const d of PY_DEPARTMENTS) {
        const s = sampleDept(d);
        if (s.rain > rain) { rain = s.rain; peakDept = s.name; }
        if (s.wind > wind) wind = s.wind;
        if (s.raudal > raudal) raudal = s.raudal;
      }
    } else {
      const d = PY_DEPARTMENTS.find((x) => x.id === drawerScope) || PY_DEPARTMENTS[1];
      const s = sampleDept(d);
      rain = s.rain;
      wind = s.wind;
      raudal = s.raudal;
      title = `${d.name} (${d.region})`;
    }

    const peak = Math.max(rain, wind, raudal);
    let headline = "Tiempo estable y sin riesgos mayores";
    let simpleText = "No se esperan lluvias intensas ni ráfagas peligrosas en este horario.";
    let badgeColor = "#22c55e";

    if (peak >= 80) {
      headline = "Tormenta fuerte y ráfagas posibles";
      simpleText = peakDept
        ? `Mayor actividad prevista cerca de ${peakDept}. Evitá circular por zonas con raudal y asegurá objetos sueltos.`
        : "Alta probabilidad de lluvia intensa, viento fuerte o raudal. Buscá resguardo seguro.";
      badgeColor = "#ef4444";
    } else if (peak >= 55) {
      headline = "Lluvias moderadas o viento en aumento";
      simpleText = peakDept
        ? `Núcleos de lluvia y ráfagas moderadas hacia ${peakDept}. Mantenete atento a actualizaciones.`
        : "Probabilidad media de lluvias o ráfagas. Conviene revisar el pronóstico antes de salir.";
      badgeColor = "#f59e0b";
    }

    return { title, rain, wind, raudal, headline, simpleText, badgeColor };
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
  const hourSeverity = $derived.by(() => {
    if (!mvpData) return [];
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
    if (!pickedPoint || !mvpData) return [];
    return forecastHours.map((h) => {
      const { grid, frame: f } = getBestGridForPoint(mvpData, h, pickedPoint.lon, pickedPoint.lat);
      const rain = sampleGridValue(f.rain, grid, pickedPoint.lon, pickedPoint.lat);
      const storm = sampleGridValue(f.storm, grid, pickedPoint.lon, pickedPoint.lat);
      const wind_gust = sampleGridValue(f.wind_gust, grid, pickedPoint.lon, pickedPoint.lat);
      const hail_proxy = sampleGridValue(f.hail_proxy, grid, pickedPoint.lon, pickedPoint.lat);
      const flash_flood = sampleGridValue(f.flash_flood, grid, pickedPoint.lon, pickedPoint.lat);
      const threat = Math.max(rain, storm, wind_gust, hail_proxy, flash_flood);
      // Real physical values from NOAA GFS 0.25 deg (never fabricate QNH)
      const qnh = f.qnh_hpa ? samplePhysicalValue(f.qnh_hpa, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const rainMmh = f.rain_mmh ? samplePhysicalValue(f.rain_mmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const gustKmh = f.gust_kmh ? samplePhysicalValue(f.gust_kmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const salljKmh = f.sallj_kmh ? samplePhysicalValue(f.sallj_kmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const cape = f.cape_jkg ? samplePhysicalValue(f.cape_jkg, grid, pickedPoint.lon, pickedPoint.lat) : null;
      return { h, rain, storm, wind_gust, hail_proxy, flash_flood, threat, qnh, rainMmh, gustKmh, salljKmh, cape };
    });
  });

  const currentPick = $derived(pickerSeries[hourIdx] ?? null);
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
      return { x, y, yQnh, val, displayLabel, qnh: s.qnh, h: s.h, barH: Math.max(2, padY + usableH - y) };
    });
  });

  function toggleStations() {
    stationsVisible = !stationsVisible;
  }

  function toggleSatellite() {
    if (!satAvailable) {
      geoError = "Satélite no disponible: el servidor no expone IR ni GLM.";
      return;
    }
    satVisible = !satVisible;
  }

  function switchDomain(next) {
    domain = next;
    if (next === "focus_py") {
      flyTo(-57.6, -24.5, 4.9);
    } else {
      flyTo(-59.0, -21.0, 2.7);
      // Continental context: show GOES-19 IR + GLM when entering the macro view.
      if (satAvailable && !satVisible) satVisible = true;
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

  function openReportHere() {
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

  onMount(async () => {
    places = migrateLegacyPlaces();
    activeSaved = activePlace();
    window.addEventListener("ara-places-changed", syncPlaces);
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
      try {
        const apiRes = await fetch("/api/mvp_hourly.json");
        if (apiRes.ok) loaded = await apiRes.json();
      } catch { /* demo fallback */ }
      try {
        const srcRes = await fetch("/api/sources");
        if (srcRes.ok) sources = await srcRes.json();
      } catch { /* demo fallback */ }
      try {
        const liveRes = await fetch("/api/stations/live");
        if (liveRes.ok) liveSnapshot = await liveRes.json();
      } catch { /* demo fallback */ }
      try {
        const glmRes = await fetch("/api/goes/glm.json");
        if (glmRes.ok) glmMeta = await glmRes.json();
      } catch { /* demo fallback */ }
      // Do not probe c13.png with a HEAD request: a missing IR artifact would
      // still surface a 404 in the console. The quantitative products summary
      // is the availability signal for C13; GLM can exist without the IR PNG.
      try {
        const prodRes = await fetch("/api/goes/products.json");
        if (prodRes.ok) {
          const products = await prodRes.json();
          satIrAvailable = products?.bands?.C13?.status === "ok";
          satIrVersion = products?.generated_utc || products?.frame_utc || "";
        }
      } catch { /* no IR */ }
      satGlmAvailable = (glmMeta?.n_flashes || 0) > 0;
    }
    if (!loaded) {
      const dataRes = await fetch("./data/mvp_hourly.json");
      loaded = await dataRes.json();
    }

    mvpData = loaded;
    // Open on the step closest to the current time, not the cycle's +0 h.
    // A GFS 00Z cycle starts at 21:00 PY the previous day; +0 h is the model
    // initial time, not "now".
    hourIdx = closestLeadIndex(loaded);

    // If the live field has a raudal signal, open on Raudal instead of the
    // broad "threat" composite. This makes the dynamic layer visible without
    // hiding the other hazards.
    const frame0 = loaded?.py_frames?.["0"]?.flash_flood || [];
    if (layer === "threat" && frame0.some((v) => Number(v) >= 30)) {
      layer = "flash_flood";
    }

    // A shared link wins over both the defaults and the raudal heuristic:
    // it encodes an explicit layer, sub-mode, domain and forecast lead.
    applySharedView(sharedView, loaded);

    if (!STATIC_MODE) {
      const loadStations = async () => {
        try {
          const res = await fetch("/api/stations/live");
          if (res.ok) liveSnapshot = await res.json();
        } catch {
          /* keep the last snapshot */
        }
      };
      loadStations();
      stationsTimer = setInterval(loadStations, 300000);
      // The NWP cycle changes every 6 h and the server reloads artifacts on a
      // 10 min cadence. Poll the same cadence so an open tab never keeps a
      // stale cycle until the user reloads the page.
      const loadMvp = async () => {
        try {
          const res = await fetch("/api/mvp_hourly.json", { cache: "no-store" });
          if (!res.ok) return;
          const payload = await res.json();
          if (payload?.meta) {
            mvpData = payload;
            if (followNow && !isPlaying && !minuteMode) {
              hourIdx = closestLeadIndex(payload);
            }
          }
        } catch {
          /* keep the last live payload */
        }
      };
      nwpTimer = setInterval(loadMvp, 600000);
      ensureNowcast(false);
      nowcastTimer = setInterval(() => loadNowcast(), 600000);
      const loadReports = async () => {
        try {
          const res = await fetch("/api/reports?format=geojson");
          if (res.ok) {
            const payload = await res.json();
            recentReports = payload.features || [];
          }
        } catch {
          /* reports are optional */
        }
      };
      loadReports();
      reportsTimer = setInterval(loadReports, 60000);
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
      window.removeEventListener("ara-places-changed", syncPlaces);
    }
    if (playTimer) clearInterval(playTimer);
    if (reportsTimer) clearInterval(reportsTimer);
    if (stationsTimer) clearInterval(stationsTimer);
    if (nowcastTimer) clearInterval(nowcastTimer);
    if (nwpTimer) clearInterval(nwpTimer);
    if (followTimer) clearInterval(followTimer);
    if (shareTimer) clearTimeout(shareTimer);
    if (slowBootTimer) clearTimeout(slowBootTimer);
  });
</script>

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
  bind:satVisible
  {satIrAvailable}
  {satIrVersion}
  {satGlmAvailable}
  {glmMeta}
  {liveSnapshot}
  reports={recentReports}
  {reportsVisible}
  {pickedPoint}
  {raudalPointsVisible}
  view={mapView}
  onPick={handleMapPick}
/>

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
  <div style="display:flex;align-items:flex-start;pointer-events:auto;">
    <div style="display:flex;flex-direction:column;align-items:center;gap:6px;">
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
      <button
        class="circle-icon-btn top-refresh-btn"
        class:spinning={refreshing}
        disabled={refreshing}
        onclick={refreshMapData}
        aria-label="Actualizar datos del mapa"
        title="Actualizar pronóstico y capas del mapa"
        style="width:36px;height:36px;opacity:0.78;"
      >
        <svg
          viewBox="0 0 24 24"
          width="17"
          height="17"
          fill="none"
          stroke="currentColor"
          stroke-width="2.1"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <polyline points="23 4 23 10 17 10" />
          <path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10" />
        </svg>
      </button>
    </div>
    {#if activeSaved && activeSavedDept}
      <button
        type="button"
        onclick={openActiveSaved}
        aria-label={`Ver ${activeSaved.label}: ${hudThreat.label}`}
        style="display:flex;align-items:center;gap:6px;margin-left:8px;padding:5px 10px;border-radius:999px;border:1px solid rgba(148,163,184,.35);background:rgba(15,23,42,.82);color:#e2e8f0;font-size:12px;cursor:pointer;pointer-events:auto;max-width:min(195px, calc(100vw - 175px));"
      >
        <span style="width:9px;height:9px;border-radius:50%;background:{hudThreat.color};flex-shrink:0;"></span>
        <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">{activeSaved.label}</span>
        <small style="color:{hudThreat.color};white-space:nowrap;">{hudThreat.label}</small>
      </button>
    {/if}
  </div>
</header>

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
        <span>🎓 Tutorial rápido</span>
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
              <strong>Lluvia vs Convección.</strong> Lluvia es probabilidad de lluvia;
              Convección es probabilidad de tormenta organizada. No son lo mismo.
            </li>
            <li>
              <strong>Movete en el tiempo.</strong> La barra +0h…+24h cambia el pronóstico.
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
            <div class="drawer-stat"><span>Lluvia</span><strong>{drawerSummary.rain}%</strong></div>
            <div class="drawer-stat"><span>Viento</span><strong>{drawerSummary.wind}%</strong></div>
            <div class="drawer-stat"><span>Raudal</span><strong>{drawerSummary.raudal}%</strong></div>
          </div>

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
      <button class="drawer-nav-btn" type="button" onclick={() => { refreshMapData(); drawerOpen = false; }}>
        <span>🔄 Actualizar mapa</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { nowcastOpen = true; drawerOpen = false; ensureNowcast(false); }}>
        <span>⏱ Ahora (0–60 min)</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { alertsOpen = true; drawerOpen = false; }}>
        <span>🔔 Configurar alertas</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { bulletinOpen = true; drawerOpen = false; }}>
        <span>📋 Boletín por Departamento</span>
        <span>›</span>
      </button>
      <button class="drawer-nav-btn" type="button" onclick={() => { reportOpen = true; drawerOpen = false; }}>
        <span>📸 Reporte ciudadano (ESWD)</span>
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
        <span>{shareStatus === "copied" ? "✅ Copiado" : shareStatus === "error" ? "⚠️ No se pudo copiar" : "🔗 Copiar enlace"}</span>
        <span aria-hidden="true" style="font-size:12px;opacity:0.85;">
          {shareStatus === "copied" ? "listo" : shareStatus === "error" ? "manual" : "📋"}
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
        <span>ℹ️ Información del sitio</span>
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
  {stationsVisible}
  bind:reportsVisible
  reportsCount={recentReports.length}
  {sheetOpen}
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
  class="locate-fab"
  class:busy={locating}
  class:sheet-open={sheetOpen}
  onclick={locateUser}
  aria-label="Ubicar mi ubicación exacta"
  title="Mi ubicación"
>
  {#if locating}
    <span class="locate-spinner" aria-hidden="true"></span>
  {:else}
    <svg
      viewBox="0 0 24 24"
      width="22"
      height="22"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      aria-hidden="true"
    >
      <circle cx="12" cy="12" r="7" />
      <line x1="12" y1="2" x2="12" y2="5" />
      <line x1="12" y1="19" x2="12" y2="22" />
      <line x1="2" y1="12" x2="5" y2="12" />
      <line x1="19" y1="12" x2="22" y2="12" />
      <circle cx="12" cy="12" r="2" fill="currentColor" />
    </svg>
  {/if}
</button>

{#if mvpData && mapHintOpen && !sheetOpen && !drawerOpen}
  <div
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
      <button class="bm-tab" type="button" onclick={savePickedPlace}>⭐ Guardar lugar</button>
      <button class="bm-tab" type="button" onclick={openReportHere}>📸 Reportar aquí</button>
      <button class="bm-tab" type="button" onclick={() => (alertsOpen = true)}>🔔 Alertas</button>
      <button class="bm-tab" type="button" onclick={copyWhatsApp}>📋 WhatsApp</button>
    </div>
    {#if saveStatus}
      <small class="sheet-note" style="display:block;color:#86efac;margin-bottom:8px;">{saveStatus}</small>
    {/if}

    {#if peakPick && !isDemoData}
      <div class="sheet-note" style="border-left:3px solid {severityColor(peakPick.threat)};">
        <strong>Pico previsto:</strong>
        +{peakPick.h}h · {Math.round(peakPick.threat * 100)}% de amenaza
        {#if peakPick.threat >= 0.5}· priorizá las acciones para esa ventana{/if}.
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
        {#each [["rain", "Lluvia"], ["storm", "Torm."], ["wind_gust", "Viento"], ["hail_proxy", "Granizo*"], ["flash_flood", "Raudal"]] as [k, lbl]}
          {@const pct = Math.round(currentPick[k] * 100)}
          {@const col = severityColor(currentPick[k])}
          <div class="hm-cell" style="border-top: 2px solid {col}">
            <span class="hm-k">{lbl}</span>
            <span class="hm-v" style="color: {col}">{pct}%</span>
          </div>
        {/each}
      </div>

      <div class="sheet-note">
        <strong>Por qué:</strong> Raudal {Math.round((currentPick.flash_flood || 0) * 100)}% combina lluvia
        {Math.round((currentPick.rain || 0) * 100)}%, humedad antecedente y susceptibilidad estática del terreno.
        Es un índice de screening, no una probabilidad calibrada ni una profundidad de inundación.
      </div>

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
        <div class="bm-tabs" style="margin-bottom:5px;" role="tablist" aria-label="Serie del meteograma">
          <button class="bm-tab" class:active={meteogramTab === "threat"} type="button" onclick={() => (meteogramTab = "threat")}>Amenaza</button>
          <button class="bm-tab" class:active={meteogramTab === "rain"} type="button" onclick={() => (meteogramTab = "rain")}>Lluvia</button>
          <button class="bm-tab" class:active={meteogramTab === "wind"} type="button" onclick={() => (meteogramTab = "wind")}>Viento</button>
        </div>
        <svg viewBox="0 0 320 72" width="100%" height="72">
          {#each svgPoints as p, idx}
            <rect
              x={(p.x - 8).toFixed(1)}
              y={p.y.toFixed(1)}
              width="16"
              height={p.barH.toFixed(1)}
              rx="3"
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
            <text x={p.x.toFixed(1)} y="70" text-anchor="middle" fill="#94a3b8" font-size="8">+{p.h}h</text>
          {/each}
          {#if svgPoints.length}
            {#if svgPoints.every((p) => p.yQnh != null)}
              <polyline
                fill="none"
                stroke="#38bdf8"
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

    <div class="sheet-note">
      {#if pickedPoint.station?.source === "DMH_EMA" || pickedPoint.station?.source === "METAR"}
        En vivo ({pickedPoint.station.source} · {pickedPoint.station.obs_local}):
        {pickedPoint.station.temp_c != null ? ` ${pickedPoint.station.temp_c}°C` : ""}
        {pickedPoint.station.qnh_hpa != null ? ` · QNH ${pickedPoint.station.qnh_hpa} hPa` : ""}
        {pickedPoint.station.wind_kmh != null ? ` · Viento ${pickedPoint.station.wind_kmh} km/h` : ""}
        {pickedPoint.station.precip_mm != null ? ` · Lluvia ${pickedPoint.station.precip_mm} mm` : ""}
        {pickedPoint.station.wx ? ` · Fenómeno: ${pickedPoint.station.wx}` : ""}
        . NO OFICIAL DMH-DINAC.
      {:else if pickedPoint.station?.peak_gust_kmh}
        Caso 2026-12-08 ({pickedPoint.station.id}): ráfaga pico {pickedPoint.station.peak_gust_kmh} km/h{pickedPoint.station.min_qnh_hpa ? `, QNH mín ${pickedPoint.station.min_qnh_hpa} hPa (${pickedPoint.station.delta_p_hpa_h} hPa/h)` : ""}. Experimental · No oficial DMH-DINAC.
      {:else}
        Radar DMH fuera de servicio desde mayo 2026: granizo es proxy sin radar. No reemplaza avisos oficiales de DMH-DINAC.
      {/if}
    </div>
  {/if}
</section>

{#if bulletinOpen}
  {#await import("./lib/BulletinModal.svelte") then { default: BulletinModal }}
    <BulletinModal
      open={bulletinOpen}
      {mvpData}
      {sources}
      activeHourIdx={hourIdx}
      onClose={() => (bulletinOpen = false)}
      onSelectDepartment={handleSelectDepartment}
      onSelectHourIdx={(idx) => {
        hourIdx = idx;
        followNow = false;
      }}
    />
  {/await}
{/if}

{#if alertsOpen}
  {#await import("./lib/AlertsModal.svelte") then { default: AlertsModal }}
    <AlertsModal
      open={alertsOpen}
      {mvpData}
      onClose={() => (alertsOpen = false)}
    />
  {/await}
{/if}

{#if reportOpen}
  {#await import("./lib/ReportModal.svelte") then { default: ReportModal }}
    <ReportModal
      open={reportOpen}
      initialDept={pickedPoint ? nearestDepartment(pickedPoint.lon, pickedPoint.lat).id : null}
      initialNote={pickedPoint ? `Reporte desde ${pickedPoint.label}` : ""}
      initialCoords={pickedPoint
        ? { lat: Math.round(pickedPoint.lat * 100) / 100, lon: Math.round(pickedPoint.lon * 100) / 100 }
        : null}
      onClose={() => (reportOpen = false)}
    />
  {/await}
{/if}

{#if scienceOpen}
  {#await import("./lib/ScienceModal.svelte") then { default: ScienceModal }}
    <ScienceModal
      open={scienceOpen}
      {mvpData}
      onClose={() => (scienceOpen = false)}
    />
  {/await}
{/if}

{#if nowcastOpen}
  {#await import("./lib/NowcastNow.svelte") then { default: NowcastNow }}
    <NowcastNow
      open={nowcastOpen}
      det={nowcastDet}
      ens={nowcastEns}
      point={nowcastPoint}
      onClose={() => (nowcastOpen = false)}
    />
  {/await}
{/if}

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
