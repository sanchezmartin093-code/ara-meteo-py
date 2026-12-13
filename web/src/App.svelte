<script>
  import { onMount, onDestroy } from "svelte";
  import maplibregl from "maplibre-gl";
  import "maplibre-gl/dist/maplibre-gl.css";
  import {
    LAYER_META,
    PY_RAUDAL_HOTSPOTS,
    classifyWatchWarning,
    formatAsuncionHour,
    getBestGridForPoint,
    getRenderGridForDomain,
    severityColor,
    renderGridToDataUrl,
    sampleGridValue,
    samplePhysicalValue,
    extractThreatContoursGeoJSON,
  } from "./lib/geo.js";
  import BulletinModal from "./lib/BulletinModal.svelte";
  import AlertsModal from "./lib/AlertsModal.svelte";
  import ReportModal from "./lib/ReportModal.svelte";
  import ScienceModal from "./lib/ScienceModal.svelte";
  import { PY_DEPARTMENTS, PY_DISTRICTS } from "./lib/departments.js";
  import { STATIC_MODE } from "./lib/mode.js";

  const MAP_STYLE_URL = "https://tiles.openfreemap.org/styles/dark";
  const MINIMAL_MAP_STYLE = {
    version: 8,
    sources: {},
    layers: [
      {
        id: "background",
        type: "background",
        paint: { "background-color": "#0b0f17" },
      },
    ],
  };

  let mapContainer;
  let windCanvas;
  let map = null;
  let pickerMarker = null;
  let playTimer = null;
  let styleTimer = null;
  let pendingDomainView = null;
  let animFrameId = null;
  let firstFrame = true;

  // Svelte 5 Runes reactive state
  let mvpData = $state(null);
  let sources = $state([]);
  let liveSnapshot = $state(null);
  let domain = $state("macro_sa");
  let layer = $state("rain");
  let hourIdx = $state(0);
  let isPlaying = $state(false);
  let particlesEnabled = $state(true);
  let stationsVisible = $state(false);
  let satVisible = $state(false);
  let satelliteRequested = false;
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

  let layersOpen = $state(false);
  let drawerOpen = $state(false);
  let weatherExplainOpen = $state(true);
  let infoMenuOpen = $state(true);

  let legendHelpOpen = $state(false);
  let drawerScope = $state("NAT");
  let searchQuery = $state("");
  let searchExpanded = $state(false);
  let searchInput = $state(null);
  $effect(() => {
    if (searchExpanded) searchInput?.focus();
  });
  let remoteHits = $state([]);
  let locating = $state(false);
  let geoError = $state("");

  const forecastHours = $derived(mvpData ? mvpData.meta.forecast_hours : [0, 1, 2, 3, 6, 12, 18, 24]);
  const activeHour = $derived(forecastHours[hourIdx] ?? 0);

  const dataBadge = $derived.by(() => {
    const mode = mvpData?.meta?.data_mode || "";
    if (mode === "demo_fallback") return "⚠ DEMO · sin GFS live";
    const src = mvpData?.meta?.nwp_source || "";
    const gefs = src.match(/GEFS\s+([0-9T:Z-]+)/);
    const cycle = gefs ? `${gefs[1].slice(11, 16)}Z` : "";
    return cycle ? `GFS/GEFS ${cycle}` : mode || "datos";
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
      // Real physical values from NOAA GFS 0.25 deg (never fabricate QNH)
      const qnh = f.qnh_hpa ? samplePhysicalValue(f.qnh_hpa, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const rainMmh = f.rain_mmh ? samplePhysicalValue(f.rain_mmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const gustKmh = f.gust_kmh ? samplePhysicalValue(f.gust_kmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const salljKmh = f.sallj_kmh ? samplePhysicalValue(f.sallj_kmh, grid, pickedPoint.lon, pickedPoint.lat) : null;
      const cape = f.cape_jkg ? samplePhysicalValue(f.cape_jkg, grid, pickedPoint.lon, pickedPoint.lat) : null;
      return { h, rain, storm, wind_gust, hail_proxy, flash_flood, qnh, rainMmh, gustKmh, salljKmh, cape };
    });
  });

  const currentPick = $derived(pickerSeries[hourIdx] ?? null);
  const watchWarning = $derived(classifyWatchWarning(currentPick, activeHour));

  const localSearchHits = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return [];
    return PY_DISTRICTS.filter((d) => d.label.toLowerCase().includes(q)).slice(0, 6);
  });

  function expandSearch() {
    searchExpanded = true;
    queueMicrotask(() => searchInput?.focus());
  }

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
    map?.flyTo({ center: [hit.lon, hit.lat], zoom: 10.5 });
    selectPoint(hit.lon, hit.lat, hit.label, null, false);
  }

  const svgPoints = $derived.by(() => {
    if (!pickerSeries.length) return [];
    const w = 320, hSvg = 72, padX = 14, padY = 10;
    const usableW = w - padX * 2;
    const usableH = hSvg - padY * 2 - 12;
    const stepX = usableW / (pickerSeries.length - 1);
    return pickerSeries.map((s, idx) => {
      const val = s[layer];
      const x = padX + idx * stepX;
      const y = padY + usableH * (1 - val);
      const yQnh = s.qnh != null
        ? padY + usableH * (1 - Math.max(0, Math.min(1, (s.qnh - 996) / 18)))
        : null;
      return { x, y, yQnh, val, qnh: s.qnh, h: s.h, barH: Math.max(2, padY + usableH - y) };
    });
  });

  function updateMapFrame() {
    if (!mvpData || !map || !map.getSource("hazard-raster")) return;
    // The image source already renders frame 0 on creation; skip the duplicate
    // first update, which would abort the in-flight initial image.
    if (firstFrame) { firstFrame = false; return; }
    const { grid, frame } = getRenderGridForDomain(mvpData, activeHour, domain);
    const [w, s, e, n] = grid.bbox;
    const update = map.getSource("hazard-raster").updateImage({
      url: renderGridToDataUrl(frame[layer], grid, { fullField: showFullField }),
      coordinates: [[w, n], [e, n], [e, s], [w, s]],
    });
    // MapLibre aborts an in-flight image when a newer frame arrives; ignore it.
    update?.catch?.(() => {});
    map.getSource("alert-polygons")?.setData(extractThreatContoursGeoJSON(frame[layer], grid));
  }

  $effect(() => {
    // Re-run whenever activeHour, layer, domain, or mvpData changes
    void activeHour;
    void layer;
    void domain;
    void mvpData;
    void showFullField;
    updateMapFrame();
    if (map?.getLayer("raudals-circle")) {
      map.setLayoutProperty("raudals-circle", "visibility", layer === "flash_flood" ? "visible" : "none");
    }
  });

  function toggleStations() {
    stationsVisible = !stationsVisible;
    if (map?.getLayer("stations-circle")) {
      map.setLayoutProperty("stations-circle", "visibility", stationsVisible ? "visible" : "none");
      map.triggerRepaint();
    }
  }

  function setSatellite(visible, silent = false) {
    satelliteRequested = visible;
    if (
      !satAvailable ||
      (!map?.getLayer("goes19-ir-layer") && !map?.getLayer("goes19-glm-layer"))
    ) {
      satVisible = false;
      if (visible && !silent) {
        geoError = "Satélite no disponible: el servidor no expone IR ni GLM.";
      }
      return;
    }
    satVisible = visible;
    const vis = visible ? "visible" : "none";
    if (map?.getLayer("goes19-ir-layer")) {
      map.setLayoutProperty("goes19-ir-layer", "visibility", vis);
    }
    if (map?.getLayer("goes19-glm-layer")) {
      map.setLayoutProperty("goes19-glm-layer", "visibility", vis);
    }
    map?.triggerRepaint();
  }

  function toggleSatellite() {
    setSatellite(!satVisible);
  }

  function applyDomainView(next) {
    if (!map) return;
    if (next === "focus_py") {
      map.flyTo({ center: [-57.6, -24.5], zoom: 4.9 });
    } else {
      map.flyTo({ center: [-59.0, -21.0], zoom: 2.7 });
      // Continental context: show GOES-19 IR + GLM when entering the macro view.
      if (!satVisible) setSatellite(true, true);
    }
  }

  function switchDomain(next) {
    domain = next;
    if (!map) {
      // The user picked a domain before the map finished booting; apply the
      // camera and satellite context once the style layers exist.
      pendingDomainView = next;
      return;
    }
    applyDomainView(next);
  }

  function togglePlay() {
    if (isPlaying) {
      clearInterval(playTimer);
      playTimer = null;
      isPlaying = false;
      return;
    }
    isPlaying = true;
    playTimer = setInterval(() => {
      hourIdx = (hourIdx + 1) % forecastHours.length;
    }, 1100);
  }

  function createPulseMarkerEl() {
    const el = document.createElement("div");
    el.className = "precision-pin";
    el.innerHTML = '<span class="pin-pulse"></span><span class="pin-core"></span>';
    return el;
  }

  function makeCircleRing(lon, lat, radiusKm = 18, steps = 36) {
    const coords = [];
    const dLat = radiusKm / 111.32;
    const dLon = radiusKm / (111.32 * Math.cos((lat * Math.PI) / 180));
    for (let i = 0; i <= steps; i++) {
      const a = (2 * Math.PI * i) / steps;
      coords.push([lon + dLon * Math.cos(a), lat + dLat * Math.sin(a)]);
    }
    return {
      type: "FeatureCollection",
      features: [
        { type: "Feature", geometry: { type: "Polygon", coordinates: [coords] }, properties: {} },
        { type: "Feature", geometry: { type: "Point", coordinates: [lon, lat] }, properties: {} },
      ],
    };
  }

  function nearestDeptLabel(lon, lat) {
    let best = null;
    let bestD = Infinity;
    for (const d of PY_DEPARTMENTS) {
      const dist = (d.lon - lon) ** 2 + (d.lat - lat) ** 2;
      if (dist < bestD) {
        bestD = dist;
        best = d;
      }
    }
    if (best && bestD < 4.5) return `Cerca de ${best.name} (${best.region})`;
    return `Ubicación (${lat.toFixed(2)}°, ${lon.toFixed(2)}°)`;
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
    pickedPoint = { lon, lat, label, station };
    sheetOpen = true;
    if (!pickerMarker && map) {
      pickerMarker = new maplibregl.Marker({ element: createPulseMarkerEl(), anchor: "center" })
        .setLngLat([lon, lat])
        .addTo(map);
    } else {
      pickerMarker?.setLngLat([lon, lat]);
    }
    map?.getSource("picked-ring")?.setData(makeCircleRing(lon, lat));
    if (resolvePlace) {
      resolveExactPlace(lon, lat, label.startsWith("📍") ? "📍" : "");
    }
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
        map?.flyTo({ center: [lon, lat], zoom: 9.2 });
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
    map?.flyTo({ center: [dept.lon, dept.lat], zoom: 6.4 });
    selectPoint(dept.lon, dept.lat, `${dept.name} (${dept.region})`);
  }

  onMount(async () => {
    const deptParam = new URLSearchParams(window.location.search).get("dept");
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

    // Wind particle canvas setup
    const ctx = windCanvas.getContext("2d");
    let particles = [];
    const resize = () => {
      windCanvas.width = window.innerWidth;
      windCanvas.height = window.innerHeight;
      const count = window.innerWidth < 640 ? 90 : 160;
      particles = Array.from({ length: count }, () => ({
        x: Math.random() * windCanvas.width,
        y: Math.random() * windCanvas.height,
        age: Math.random() * 60,
        maxAge: 45 + Math.random() * 55,
      }));
    };
    window.addEventListener("resize", resize);
    resize();

    const animate = () => {
      if (!particlesEnabled) {
        ctx.clearRect(0, 0, windCanvas.width, windCanvas.height);
      } else {
        ctx.globalCompositeOperation = "destination-in";
        ctx.fillStyle = "rgba(0, 0, 0, 0.86)";
        ctx.fillRect(0, 0, windCanvas.width, windCanvas.height);
        ctx.globalCompositeOperation = "source-over";
        ctx.strokeStyle = "rgba(255, 255, 255, 0.45)";
        ctx.lineWidth = 1.2;

        const phase = hourIdx * 0.25;
        ctx.beginPath();
        for (const p of particles) {
          const nx = p.x / windCanvas.width;
          const ny = p.y / windCanvas.height;
          const angle = -0.55 + Math.sin(nx * 4.2 + phase) * 0.45 + Math.cos(ny * 3.5) * 0.3;
          const speed = 1.5 + 0.9 * Math.sin((nx + ny) * 3.0 + phase);
          const nxPos = p.x + Math.cos(angle) * speed;
          const nyPos = p.y + Math.sin(angle) * speed;
          ctx.moveTo(p.x, p.y);
          ctx.lineTo(nxPos, nyPos);
          p.x = nxPos;
          p.y = nyPos;
          p.age += 1;
          if (p.age > p.maxAge || p.x < 0 || p.x > windCanvas.width || p.y < 0 || p.y > windCanvas.height) {
            p.x = Math.random() * windCanvas.width;
            p.y = Math.random() * windCanvas.height;
            p.age = 0;
          }
        }
        ctx.stroke();
      }
      animFrameId = requestAnimationFrame(animate);
    };
    animFrameId = requestAnimationFrame(animate);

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

    map = new maplibregl.Map({
      container: mapContainer,
      style: MAP_STYLE_URL,
      center: [-59.0, -21.0],
      zoom: 2.7,
      attributionControl: false,
    });
    map.addControl(new maplibregl.AttributionControl({ compact: true }), "bottom-left");

    let styleFallback = false;
    let handlersBound = false;

    function addWeatherLayers() {
      if (!map || map.getLayer("hazard-raster-layer")) return;
      map.resize();
      const { grid, frame: frame0 } = getRenderGridForDomain(loaded, 0, domain);
      const [w, s, e, n] = grid.bbox;
      const layers = map.getStyle().layers || [];
      const firstLabel = layers.find((l) => l.type === "symbol")?.id;

      map.addSource("hazard-raster", {
        type: "image",
        url: renderGridToDataUrl(frame0[layer], grid, { fullField: showFullField }),
        coordinates: [[w, n], [e, n], [e, s], [w, s]],
      });
      map.addLayer(
        {
          id: "hazard-raster-layer",
          type: "raster",
          source: "hazard-raster",
          paint: { "raster-opacity": 0.72, "raster-resampling": "linear", "raster-fade-duration": 0 },
        },
        firstLabel
      );

      // Live GOES-19 ABI C13 Infrared Satellite PNG + GLM Lightning Flashes
      // (South America). Only add the sources that actually exist: the live
      // server may expose GLM without the IR PNG.
      if (satIrAvailable) {
        map.addSource("goes19-ir", {
          type: "image",
          url: `/api/goes/c13.png?v=${encodeURIComponent(satIrVersion)}`,
          coordinates: [[-82.0, 13.0], [-34.0, 13.0], [-34.0, -56.0], [-82.0, -56.0]],
        });
        map.addLayer(
          {
            id: "goes19-ir-layer",
            type: "raster",
            source: "goes19-ir",
            layout: { visibility: satVisible ? "visible" : "none" },
            paint: { "raster-opacity": 0.85, "raster-resampling": "linear" },
          },
          firstLabel
        );
      }

      if (satGlmAvailable) {
        const glmFeatures = (glmMeta?.flashes || []).map(([lon, lat]) => ({
          type: "Feature",
          geometry: { type: "Point", coordinates: [lon, lat] },
          properties: {},
        }));
        map.addSource("goes19-glm", {
          type: "geojson",
          data: { type: "FeatureCollection", features: glmFeatures },
        });
        map.addLayer({
          id: "goes19-glm-layer",
          type: "circle",
          source: "goes19-glm",
          layout: { visibility: satVisible ? "visible" : "none" },
          paint: {
            "circle-radius": 2.4,
            "circle-color": "#fde047",
            "circle-opacity": 0.9,
            "circle-stroke-width": 0.5,
            "circle-stroke-color": "#ffffff",
          },
        });
      }

      if (satelliteRequested && satAvailable) {
        if (map.getLayer("goes19-ir-layer")) {
          map.setLayoutProperty("goes19-ir-layer", "visibility", "visible");
        }
        if (map.getLayer("goes19-glm-layer")) {
          map.setLayoutProperty("goes19-glm-layer", "visibility", "visible");
        }
        satVisible = true;
      }

      // Paraguay administrative boundaries (Natural Earth 10m/50m, public domain).
      // The national outline is emphasised; departments are a subtle reference grid.
      map.addSource("py-departments", {
        type: "geojson",
        data: "/data/paraguay_adm1.geojson",
      });
      map.addLayer(
        {
          id: "py-departments-line",
          type: "line",
          source: "py-departments",
          paint: {
            "line-color": "#94a3b8",
            "line-width": 0.6,
            "line-opacity": 0.26,
            "line-dasharray": [1.5, 3],
          },
        },
        firstLabel
      );

      map.addSource("py-border", {
        type: "geojson",
        data: "/data/paraguay_adm0.geojson",
      });
      map.addLayer(
        {
          id: "py-border-glow",
          type: "line",
          source: "py-border",
          paint: {
            "line-color": "#bfdbfe",
            "line-width": 7,
            "line-opacity": 0.14,
            "line-blur": 5,
          },
        },
        firstLabel
      );
      map.addLayer(
        {
          id: "py-border-line",
          type: "line",
          source: "py-border",
          paint: {
            "line-color": "#e2e8f0",
            "line-width": 2.1,
            "line-opacity": 0.9,
          },
        },
        firstLabel
      );

      map.addSource("alert-polygons", {
        type: "geojson",
        data: extractThreatContoursGeoJSON(frame0[layer], grid),
      });
      map.addLayer({
        id: "alert-polygons-line",
        type: "line",
        source: "alert-polygons",
        layout: { "line-cap": "round", "line-join": "round" },
        paint: {
          "line-color": ["match", ["get", "level"], "naranja", "#f97316", "#facc15"],
          "line-width": ["match", ["get", "level"], "naranja", 2.6, 1.8],
          "line-opacity": 0.92,
        },
      });

      const stationList =
        liveSnapshot?.stations?.length > 0 ? liveSnapshot.stations : loaded.stations;

      map.addSource("stations", {
        type: "geojson",
        data: {
          type: "FeatureCollection",
          features: stationList.map((st) => ({
            type: "Feature",
            properties: st,
            geometry: { type: "Point", coordinates: [st.lon, st.lat] },
          })),
        },
      });
      map.addLayer({
        id: "stations-circle",
        type: "circle",
        source: "stations",
        layout: { visibility: stationsVisible ? "visible" : "none" },
        paint: {
          "circle-radius": ["match", ["get", "severity"], "storm", 8, "rain", 7, 5.5],
          "circle-color": [
            "match",
            ["get", "severity"],
            "storm",
            "#ef4444",
            "rain",
            "#eab308",
            "#38bdf8",
          ],
          "circle-stroke-width": 2,
          "circle-stroke-color": "#0b0f17",
        },
      });

      if (!handlersBound) {
        map.on("click", "stations-circle", (ev) => {
          ev.originalEvent.stopPropagation();
          const p = ev.features[0].properties;
          selectPoint(Number(p.lon), Number(p.lat), `${p.id} — ${p.name}`, p);
        });
      }

      map.addSource("raudals", {
        type: "geojson",
        data: {
          type: "FeatureCollection",
          features: PY_RAUDAL_HOTSPOTS.map((r) => ({
            type: "Feature",
            properties: r,
            geometry: { type: "Point", coordinates: [r.lon, r.lat] },
          })),
        },
      });
      map.addLayer({
        id: "raudals-circle",
        type: "circle",
        source: "raudals",
        layout: { visibility: layer === "flash_flood" ? "visible" : "none" },
        paint: {
          "circle-radius": 6,
          "circle-color": "#f59e0b",
          "circle-stroke-width": 2,
          "circle-stroke-color": "#0b0f17",
        },
      });
      if (!handlersBound) {
        map.on("click", "raudals-circle", (ev) => {
          ev.originalEvent.stopPropagation();
          const p = ev.features[0].properties;
          selectPoint(Number(p.lon), Number(p.lat), `🌊 Punto Raudal: ${p.name}`);
        });
      }

      map.addSource("picked-ring", {
        type: "geojson",
        data: { type: "FeatureCollection", features: [] },
      });

      // Live storm ETA trajectory vectors (Phase 2 cell tracking)
      const friendlyStation = (s) =>
        s.replace("SGAS", "Asunción").replace("SGES", "Ciudad del Este").replace("SARE", "Resistencia");
      const etaFeatures = (loaded.eta_vectors || []).flatMap((v) => [
        {
          type: "Feature",
          properties: { label: friendlyStation(v.eta_label) },
          geometry: { type: "LineString", coordinates: [[v.lon0, v.lat0], [v.lon1, v.lat1]] },
        },
        {
          type: "Feature",
          properties: { label: friendlyStation(v.eta_label) },
          geometry: { type: "Point", coordinates: [v.lon1, v.lat1] },
        },
      ]);
      map.addSource("eta-vectors", {
        type: "geojson",
        data: { type: "FeatureCollection", features: etaFeatures },
      });
      map.addLayer({
        id: "eta-vectors-line",
        type: "line",
        source: "eta-vectors",
        filter: ["==", "$type", "LineString"],
        paint: {
          "line-color": "#f472b6",
          "line-width": 2.4,
          "line-dasharray": [3, 2],
        },
      });
      map.addLayer({
        id: "eta-vectors-label",
        type: "symbol",
        source: "eta-vectors",
        filter: ["==", "$type", "Point"],
        layout: {
          "text-field": ["get", "label"],
          "text-size": 10,
          "text-font": ["Noto Sans Bold"],
          "text-offset": [0, -1.0],
        },
        paint: {
          "text-color": "#f9a8d4",
          "text-halo-color": "#0b0f17",
          "text-halo-width": 1.5,
        },
      });
      map.addLayer({
        id: "picked-ring-fill",
        type: "fill",
        source: "picked-ring",
        filter: ["==", "$type", "Polygon"],
        paint: { "fill-color": "#ffffff", "fill-opacity": 0.08 },
      });
      map.addLayer({
        id: "picked-ring-line",
        type: "line",
        source: "picked-ring",
        filter: ["==", "$type", "Polygon"],
        paint: { "line-color": "#ffffff", "line-width": 1.6, "line-dasharray": [3, 2], "line-opacity": 0.85 },
      });

      if (!handlersBound) {
        map.on("click", (ev) => {
          const feats = map.queryRenderedFeatures(ev.point, { layers: ["stations-circle", "raudals-circle"] });
          if (feats.length > 0) return;
          const { lng, lat } = ev.lngLat;
          selectPoint(lng, lat, nearestDeptLabel(lng, lat), null, true);
        });
        handlersBound = true;
      }

      if (pendingDomainView) {
        const next = pendingDomainView;
        pendingDomainView = null;
        applyDomainView(next);
      }

      mvpData = loaded;
    }

    map.on("load", addWeatherLayers);
    map.on("style.load", addWeatherLayers);

    // If the external basemap style stalls, fall back to a local dark style so
    // the hazard raster and borders still render instead of a black map.
    styleTimer = setTimeout(() => {
      if (!map || map.isStyleLoaded() || styleFallback) return;
      styleFallback = true;
      map.setStyle(MINIMAL_MAP_STYLE);
    }, 12000);
    map.once("style.load", () => {
      if (styleTimer) clearTimeout(styleTimer);
    });
    map.on("error", (e) => {
      const msg = String(e?.error?.message || e?.error || "");
      if (!styleFallback && !map.isStyleLoaded() && /style|sprite|glyphs|failed to fetch/i.test(msg)) {
        styleFallback = true;
        map.setStyle(MINIMAL_MAP_STYLE);
      }
    });
  });

  onDestroy(() => {
    if (playTimer) clearInterval(playTimer);
    if (styleTimer) clearTimeout(styleTimer);
    if (animFrameId) cancelAnimationFrame(animFrameId);
    map?.remove();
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
    <a href="/agentes/">API y agentes</a>
    <a href="/privacidad/">Privacidad y descargos</a>
  </nav>
</div>

<div id="map" bind:this={mapContainer}></div>
<canvas id="wind-canvas" bind:this={windCanvas}></canvas>

<header class="topbar">
  <div style="display:flex;align-items:center;pointer-events:auto;">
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
                  pickLocation(d.lon, d.lat, `${d.name}, Paraguay`);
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
        onclick={() => switchDomain("focus_py")}
        title="Grilla fina de Paraguay (165×165)"
      >
        🇵🇾 Paraguay
      </button>
      <button
        class="domain-btn"
        class:active={domain === "macro_sa"}
        onclick={() => switchDomain("macro_sa")}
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
        onclick={toggleSatellite}
        disabled={!satAvailable}
        aria-label={satAvailable ? "Satélite GOES-19 IR y rayos GLM" : "Satélite no disponible"}
        title={satAvailable ? "Satélite GOES-19 IR + rayos GLM" : "El servidor no expone IR ni GLM"}
      >
        <span class="ico">🛰</span><span class="lbl">Sat</span>
      </button>
      <button
        class="rail-btn"
        class:active={stationsVisible}
        onclick={toggleStations}
        aria-label="Mostrar u ocultar estaciones"
        title="Estaciones de superficie"
      >
        <span class="ico">📡</span><span class="lbl">Estac</span>
      </button>
    </nav>
  {/if}
</div>

{#if !searchExpanded}
  <button
    class="search-fab"
    onclick={expandSearch}
    aria-label="Buscar ciudad o barrio"
    title="Buscar"
  >
    <svg
      viewBox="0 0 24 24"
      width="18"
      height="18"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      aria-hidden="true"
    >
      <circle cx="11" cy="11" r="7" />
      <line x1="16.5" y1="16.5" x2="21" y2="21" />
    </svg>
  </button>
{:else}
  <div
    class="top-search"
    role="search"
    aria-label="Buscar ciudad o barrio"
    onfocusout={(e) => {
      if (!e.currentTarget.contains(e.relatedTarget)) searchExpanded = false;
    }}
  >
    <div class="top-search-row">
      <svg
        viewBox="0 0 24 24"
        width="17"
        height="17"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        aria-hidden="true"
      >
        <circle cx="11" cy="11" r="7" />
        <line x1="16.5" y1="16.5" x2="21" y2="21" />
      </svg>
      <input
        bind:this={searchInput}
        type="search"
        placeholder="Buscar ciudad o barrio…"
        bind:value={searchQuery}
        onkeydown={(e) => {
          if (e.key === "Enter") runRemoteSearch();
          if (e.key === "Escape") searchExpanded = false;
        }}
        aria-label="Buscar ciudad o barrio"
      />
      <button
        class="top-search-clear"
        type="button"
        onclick={() => {
          if (searchQuery) {
            searchQuery = "";
            remoteHits = [];
          } else {
            searchExpanded = false;
          }
        }}
        aria-label={searchQuery ? "Limpiar búsqueda" : "Cerrar búsqueda"}
      >
        ✕
      </button>
    </div>
    {#if localSearchHits.length || remoteHits.length}
      <div class="top-search-hits">
        {#each localSearchHits as hit}
          <button class="search-hit" onclick={() => jumpToPlace(hit)}>📍 {hit.label}</button>
        {/each}
        {#each remoteHits as hit}
          <button class="search-hit remote" onclick={() => jumpToPlace(hit)}>🌐 {hit.label}</button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<button
  class="locate-fab"
  class:busy={locating}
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

<section class="sheet" class:open={sheetOpen} aria-live="polite">
  {#if pickedPoint && currentPick}
    <div class="sheet-head">
      <div>
        <div class="sheet-title">{pickedPoint.label}</div>
        <div class="sheet-sub">
          {pickedPoint.station
            ? `${pickedPoint.station.status} · Paso +${activeHour}h`
            : `${pickedPoint.lat.toFixed(2)}°, ${pickedPoint.lon.toFixed(2)}° · Paso +${activeHour}h`}
        </div>
      </div>
      <button class="sheet-close" onclick={() => (sheetOpen = false)} aria-label="Cerrar panel">✕</button>
    </div>

    {#if watchWarning}
      <div class="ww-banner" style="border-left: 3px solid {watchWarning.color}">
        <strong style="color:{watchWarning.color}">{watchWarning.badge}</strong>
        <span>{watchWarning.action}</span>
        <small style="opacity:0.8;display:block;margin-top:2px;">
          Evidencia: {mvpData?.meta?.data_mode === "demo_fallback" ? "Datos demo · no usar como alerta" : mvpData?.meta?.data_mode === "live_gfs_0p25" ? "GFS 0.25 + GOES-19 + Estaciones" : "Grilla base"} · Experimental NO OFICIAL DMH
        </small>
      </div>
    {:else if currentPick}
      <div class="ww-banner" style="border-left: 3px solid #22c55e">
        <strong style="color:#22c55e">🟢 SIN AMENAZA SIGNIFICATIVA (+{activeHour}h)</strong>
        <span>Monitoreo continuo activo para esta zona. Sin señales de ráfagas o raudal sobre umbral.</span>
        <small style="opacity:0.8;display:block;margin-top:2px;">
          Fuentes: {mvpData?.meta?.data_mode === "demo_fallback" ? "Datos demo" : mvpData?.meta?.data_mode === "live_gfs_0p25" ? "GFS 0.25 + GOES-19" : "Base"} · NO OFICIAL DMH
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

    <div class="meteogram-box">
      <div class="meteogram-title">
        <span>
          {currentPick.qnh != null ? `GFS Real: QNH ${currentPick.qnh.toFixed(1)} hPa` : "Meteograma"}
          {currentPick.rainMmh != null ? ` · ${currentPick.rainMmh.toFixed(1)} mm/h` : ""}
          {currentPick.gustKmh != null ? ` · ${currentPick.gustKmh.toFixed(0)} km/h` : ""}
        </span>
        <span>{LAYER_META[layer].full}</span>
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
          />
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

<BulletinModal
  open={bulletinOpen}
  {mvpData}
  {sources}
  activeHourIdx={hourIdx}
  onClose={() => (bulletinOpen = false)}
  onSelectDepartment={handleSelectDepartment}
  onSelectHourIdx={(idx) => (hourIdx = idx)}
/>

<AlertsModal
  open={alertsOpen}
  {mvpData}
  onClose={() => (alertsOpen = false)}
/>

<ReportModal
  open={reportOpen}
  onClose={() => (reportOpen = false)}
/>

<ScienceModal
  open={scienceOpen}
  {mvpData}
  onClose={() => (scienceOpen = false)}
/>

<footer class="timeline-dock">
  <div class="dock-row">
    <button class="play-fab" onclick={togglePlay} aria-label="Reproducir animación">
      {isPlaying ? "⏸" : "▶"}
    </button>
    <div class="slider-wrap">
      <div class="slider-meta">
        <strong>
          +{activeHour}h · {formatAsuncionHour(mvpData?.meta?.generated_utc, activeHour)} PY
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
