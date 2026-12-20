<script>
  import { onMount, onDestroy } from "svelte";
  import "maplibre-gl/dist/maplibre-gl.css";
  import {
    PY_RAUDAL_HOTSPOTS,
    getRenderGridForDomain,
    hazardIndex,
    sampleGridValue,
    isNumericArray,
    renderGridToCanvas,
    extractContours,
    extractThreatContoursGeoJSON,
    severityArray,
    RAIN_THRESHOLDS,
    CAPE_THRESHOLDS,
  } from "./geo.js";
  import { applyPilotKernel } from "./raudalKernel.js";
  import { PY_DEPARTMENTS } from "./departments.js";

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
  // Keep the dark basemap geography and progressively reveal neighborhoods,
  // waterways and street names as the user zooms in, avoiding visual clutter.
  const HIDDEN_BASEMAP_LAYERS = new Set([
    "place_state",
    "place_other",
    "place_country_minor",
    "place_country_other",
    "road_oneway",
    "road_oneway_opposite",
    "poi",
  ]);

  const PROGRESSIVE_LABEL_RULES = {
    place_village: { minzoom: 9.5, opacity: ["interpolate", ["linear"], ["zoom"], 9.5, 0.45, 11.5, 0.85] },
    highway_name_motorway: { minzoom: 10.5, opacity: ["interpolate", ["linear"], ["zoom"], 10.5, 0.5, 12.5, 0.88] },
    place_suburb: { minzoom: 11.5, opacity: ["interpolate", ["linear"], ["zoom"], 11.5, 0.45, 13.5, 0.9] },
    water_name: { minzoom: 11.5, opacity: ["interpolate", ["linear"], ["zoom"], 11.5, 0.45, 13.5, 0.8] },
    highway_name_other: { minzoom: 13.5, opacity: ["interpolate", ["linear"], ["zoom"], 13.5, 0.25, 15.0, 0.88] },
  };

  async function loadCleanMapStyle() {
    const res = await fetch(MAP_STYLE_URL, { cache: "force-cache" });
    if (!res.ok) return null;
    const style = await res.json();
    if (!style || !Array.isArray(style.layers)) return null;
    style.layers = style.layers
      .filter((layer) => !HIDDEN_BASEMAP_LAYERS.has(layer.id))
      .map((layer) => {
        const rule = PROGRESSIVE_LABEL_RULES[layer.id];
        if (!rule) return layer;
        return {
          ...layer,
          minzoom: Math.max(layer.minzoom ?? 0, rule.minzoom),
          paint: {
            ...(layer.paint || {}),
            "text-opacity": rule.opacity,
            "text-halo-color": "#0e1116",
            "text-halo-width": 1.4,
          },
        };
      });
    return style;
  }

  let {
    data = null,
    nowcast = null,
    raudalNowcast = null,
    domain = "macro_sa",
    layer = "rain",
    windMode = "speed",
    rainMode = "rate",
    stormMode = "cape",
    raudalMode = "risk",
    activeHour = 0,
    showFullField = false,
    raudalPointsVisible = false,
    particlesEnabled = true,
    stationsVisible = $bindable(false),
    aedesVisible = $bindable(false),
    hydroVisible = $bindable(false),
    hydroDayOffset = 0,
    weathernextData = null,
    hydroData = null,
    onSelectHydro = () => {},
    onSelectAedes = () => {},
    satVisible = $bindable(false),
    satIrAvailable = false,
    satIrVersion = "",
    satFrameUrl = "",
    satGlmAvailable = false,
    satIsLatest = true,
    satOpacity = 1.0,
    glmMeta = null,
    goesMotion = null,
    liveSnapshot = null,
    reports = [],
    raudalTrail = { type: "FeatureCollection", features: [] },
    reportsVisible = true,
    pickedPoint = null,
    view = null,
    onPick = () => {},
    onHover = () => {},
    onMapInteract = () => {},
  } = $props();

  let mapContainer;
  let windCanvas;
  let maplibregl = null;
  let map = null;
  let pickerMarker = null;
  let styleTimer = null;
  let animFrameId = null;
  let firstFrame = true;
  let handlersBound = false;
  let pendingView = null;
  let appliedViewTick = 0;
  let frameUpdateRaf = 0;
  let adm1GeoCache = null;
  let activePopup = null;

  function normDept(name) {
    return String(name || "")
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .replace(/\./g, "")
      .trim();
  }

  function gaugeSnapshotAt(g, dayOff) {
    const tl = g.timeline || [];
    const hit = tl.find((t) => t.day_offset === dayOff) || tl[tl.length - 1];
    if (!hit) {
      return {
        discharge: g.forecast_7d_peak_m3s,
        ratio: g.anomaly_ratio,
        status: g.status,
      };
    }
    return {
      discharge: hit.discharge_m3s,
      ratio: hit.ratio,
      status: hit.status,
    };
  }

  function buildHydroGeoJson(data, dayOff = 0) {
    const gauges = data?.gauges || [];
    return {
      type: "FeatureCollection",
      features: gauges
        .filter((g) => Number.isFinite(Number(g.snapped_lon ?? g.lon)) && Number.isFinite(Number(g.snapped_lat ?? g.lat)))
        .map((g) => {
          const snap = gaugeSnapshotAt(g, dayOff);
          return {
            type: "Feature",
            properties: {
              id: g.id,
              name: g.name,
              river: g.river,
              discharge_m3s: snap.discharge,
              anomaly_ratio: snap.ratio,
              status: snap.status,
              trend: g.trend,
              glyph: ({ crecida_alta: "▲", alerta: "▲", vigilancia: "◆" })[snap.status] || "●",
            },
            geometry: {
              type: "Point",
              coordinates: [Number(g.snapped_lon ?? g.lon), Number(g.snapped_lat ?? g.lat)],
            },
          };
        }),
    };
  }

  function buildHydroCorridorGeoJson(data, dayOff = 0) {
    const gauges = data?.gauges || [];
    const byId = new Map(gauges.map((g) => [g.id, g]));
    const chains = [
      ["py-bahia-negra", "py-concepcion", "py-asuncion", "py-alberdi", "py-pilar"],
      ["py-salto-guaira", "py-cde", "py-encarnacion"],
    ];
    const features = [];
    for (const chain of chains) {
      for (let i = 0; i < chain.length - 1; i++) {
        const a = byId.get(chain[i]);
        const b = byId.get(chain[i + 1]);
        if (!a || !b) continue;
        const sa = gaugeSnapshotAt(a, dayOff);
        const sb = gaugeSnapshotAt(b, dayOff);
        const maxRatio = Math.max(Number(sa.ratio || 1), Number(sb.ratio || 1));
        let status = "normal";
        if (maxRatio >= 1.8) status = "crecida_alta";
        else if (maxRatio >= 1.35) status = "alerta";
        else if (maxRatio >= 1.15) status = "vigilancia";
        features.push({
          type: "Feature",
          properties: { status, ratio: maxRatio, river: a.river },
          geometry: {
            type: "LineString",
            coordinates: [
              [Number(a.snapped_lon ?? a.lon), Number(a.snapped_lat ?? a.lat)],
              [Number(b.snapped_lon ?? b.lon), Number(b.snapped_lat ?? b.lat)],
            ],
          },
        });
      }
    }
    return { type: "FeatureCollection", features };
  }

  async function refreshAedesLayer() {
    if (!map || !layersReady || !map.getSource("aedes-adm1")) return;
    if (!aedesVisible && !weathernextData?.departments?.length) return;
    if (!adm1GeoCache) {
      try {
        const res = await fetch("/data/paraguay_adm1.geojson");
        if (res.ok) adm1GeoCache = await res.json();
      } catch {
        return;
      }
    }
    if (!adm1GeoCache) return;
    const byDept = new Map();
    for (const d of weathernextData?.departments || []) {
      byDept.set(normDept(d.department), d);
    }
    const enriched = {
      type: "FeatureCollection",
      features: (adm1GeoCache.features || []).map((f) => {
        const rawName = f.properties?.name || "";
        const match = byDept.get(normDept(rawName));
        const risk = match?.aedes_risk || {};
        return {
          ...f,
          properties: {
            ...f.properties,
            department: match?.department || rawName,
            phase: risk.phase || "baja_presion",
            priority_score: Number(risk.priority_score ?? 0),
          },
        };
      }),
    };
    map.getSource("aedes-adm1").setData(enriched);
  }

  function refreshHydroLayer() {
    if (!map || !layersReady) return;
    if (map.getSource("hydro-gauges")) {
      map.getSource("hydro-gauges").setData(buildHydroGeoJson(hydroData, hydroDayOffset));
    }
    if (map.getSource("hydro-corridor")) {
      map.getSource("hydro-corridor").setData(buildHydroCorridorGeoJson(hydroData, hydroDayOffset));
    }
  }
  let lastMacroRenderKey = "";
  let lastNowcastRenderRef = null;
  let lastNowcastOptionsKey = "";
  let lastContourKey = "";
  let appliedRasterVisibility = "";
  let renderedMacroOnce = false;
  let windCleared = false;

  let mapReady = $state(false);
  let layersReady = $state(false);
  let appliedSatVersion = "";
  let appliedGlmCount = -1;
  let hoverPopup = null;
  // Plain variable, not `$state`: applyPilotKernel mutates each feature in
  // place and refreshes the source. A reactive proxy here re-triggers the map
  // effect on every property write, which hangs the renderer.
  let pilotData = null;
  let pilotLoading = false;
  let localSusceptibility = null;
  const focusRasterCanvas = typeof document !== "undefined" ? document.createElement("canvas") : null;
  const macroRasterCanvas = typeof document !== "undefined" ? document.createElement("canvas") : null;

  function createPulseMarkerEl() {
    const el = document.createElement("div");
    el.className = "precision-pin";
    el.title = "Punto seleccionado — tu resumen del mapa";
    el.innerHTML = '<span class="pin-pulse"></span><span class="pin-core"></span>';
    return el;
  }

  function escapeHtml(value) {
    return String(value ?? "").replace(/[&<>"']/g, (ch) => ({
      "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
    })[ch]);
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

  function emitPick(lon, lat, label, station = null, resolvePlace = false) {
    onPick({ lon, lat, label, station, resolvePlace });
  }

  function syncPicked(point) {
    if (!map || !layersReady) return;
    if (!point) {
      pickerMarker?.remove();
      pickerMarker = null;
      map.getSource("picked-ring")?.setData({ type: "FeatureCollection", features: [] });
      return;
    }
    if (!pickerMarker) {
      pickerMarker = new maplibregl.Marker({ element: createPulseMarkerEl(), anchor: "center" })
        .setLngLat([point.lon, point.lat])
        .addTo(map);
    } else {
      pickerMarker.setLngLat([point.lon, point.lat]);
    }
    pickerMarker?.getElement?.().setAttribute?.("title", `Punto seleccionado: ${point.label || `${point.lat.toFixed(2)}°, ${point.lon.toFixed(2)}°`}`);
    map.getSource("picked-ring")?.setData(makeCircleRing(point.lon, point.lat));
  }

  const EMPTY_CONTOURS = {
    lines: { type: "FeatureCollection", features: [] },
    labels: { type: "FeatureCollection", features: [] },
  };

  function scheduleUpdateMapFrame() {
    if (typeof requestAnimationFrame !== "function") {
      updateMapFrame();
      return;
    }
    if (frameUpdateRaf) return;
    frameUpdateRaf = requestAnimationFrame(() => {
      frameUpdateRaf = 0;
      updateMapFrame();
    });
  }

  function frameRenderKey(frame, domainKey, extra = "") {
    const stamp = frame?._stamp ?? `${data?.meta?.generated_utc || ""}:${activeHour}:${domainKey}`;
    return `${stamp}|${layer}|${windMode}|${rainMode}|${stormMode}|${raudalMode}|${showFullField ? 1 : 0}|${extra}`;
  }

  let emptyLayerNote = $state("");
  const canvasPauseTimers = new WeakMap();

  // MapLibre GL CanvasSource with animate:false skips texture.update() after the
  // first frame. Briefly enable _playing so the next render uploads the pixels.
  function flushCanvasSource(src) {
    if (!src || !map) return;
    if (typeof src.play === "function" && typeof src.pause === "function") {
      const prev = canvasPauseTimers.get(src);
      if (prev) clearTimeout(prev);
      src.play();
      map.triggerRepaint();
      const tid = setTimeout(() => {
        try {
          src.pause();
        } catch {
          // ignore if removed during teardown
        }
        canvasPauseTimers.delete(src);
      }, 120);
      canvasPauseTimers.set(src, tid);
    } else {
      map.triggerRepaint();
    }
  }

  function arrayMax(arr) {
    if (!isNumericArray(arr) || arr.length === 0) return 0;
    let max = 0;
    for (let i = 0; i < arr.length; i++) {
      const v = Number(arr[i]);
      if (Number.isFinite(v) && v > max) max = v;
    }
    return max;
  }

  const EMPTY_LAYER_LABELS = {
    threat: "Sin amenazas significativas en esta hora",
    rain: "Sin lluvia significativa en esta hora",
    storm: "Sin actividad convectiva relevante en esta hora",
    wind_gust: "Sin ráfagas fuertes en esta hora",
    hail_proxy: "Sin potencial de granizo en esta hora",
    flash_flood: "Sin riesgo de raudal en esta hora",
  };

  function updateMapFrame() {
    if (!map || !layersReady || !map.getSource("hazard-raster")) return;
    // The image source already renders the current frame on creation; skip the
    // duplicate first update, which would abort the in-flight initial image.
    if (firstFrame) {
      firstFrame = false;
      return;
    }
    const mode = rasterMode();
    const applyImage = (sourceId, targetCanvas, grid, values, key, forceFull = false) => {
      const src = map?.getSource(sourceId);
      if (!src || !targetCanvas) return;
      if (sourceId === "hazard-raster-macro" && key === lastMacroRenderKey) return;
      const [w, s, e, n] = grid.bbox;
      renderGridToCanvas(targetCanvas, values, grid, {
        fullField: showFullField || forceFull,
        mode,
        layer,
      });
      src.setCoordinates?.([[w, n], [e, n], [e, s], [w, s]]);
      if (sourceId === "hazard-raster-macro") {
        lastMacroRenderKey = key;
        renderedMacroOnce = true;
      }
      flushCanvasSource(src);
    };

    // Single seamless South America raster so Paraguay has no brighter double-stacked box.
    let macro = gridValuesFor("macro_sa");
    if (!macro && !renderedMacroOnce) macro = gridValuesFor("focus_py");
    if (macro) {
      applyImage(
        "hazard-raster-macro",
        macroRasterCanvas,
        macro.grid,
        macro.values,
        frameRenderKey(macro.frame, "macro_sa", "macro"),
        true
      );
    }

    const hasNowcast = Boolean(nowcast?.grid && isNumericArray(nowcast.values));
    if (hasNowcast) {
      const nowcastOptionsKey = `${layer}|${mode}|${showFullField ? 1 : 0}`;
      if (nowcast !== lastNowcastRenderRef || nowcastOptionsKey !== lastNowcastOptionsKey) {
        const [w, s, e, n] = nowcast.grid.bbox;
        const src = map?.getSource("hazard-raster");
        if (src) {
          renderGridToCanvas(focusRasterCanvas, nowcast.values, nowcast.grid, {
            fullField: showFullField,
            mode,
            layer,
          });
          src.setCoordinates?.([[w, n], [e, n], [e, s], [w, s]]);
          lastNowcastRenderRef = nowcast;
          lastNowcastOptionsKey = nowcastOptionsKey;
          flushCanvasSource(src);
        }
      }
    }
    const rasterVisibility = hasNowcast ? "focus" : "macro";
    if (rasterVisibility !== appliedRasterVisibility) {
      appliedRasterVisibility = rasterVisibility;
      if (map?.getLayer("hazard-raster-layer")) {
        map.setLayoutProperty("hazard-raster-layer", "visibility", hasNowcast ? "visible" : "none");
      }
      if (map?.getLayer("hazard-raster-macro-layer")) {
        map.setLayoutProperty("hazard-raster-macro-layer", "visibility", hasNowcast ? "none" : "visible");
      }
    }

    const active = currentGridValues();
    if (hasNowcast) {
      emptyLayerNote = "";
      if (lastContourKey !== "nowcast-empty") {
        lastContourKey = "nowcast-empty";
        map.getSource("alert-polygons")?.setData(EMPTY_CONTOURS.lines);
        map.getSource("alert-contour-label-points")?.setData(EMPTY_CONTOURS.labels);
      }
      return;
    }
    // While a scrubbed hour is still downloading, keep the previous contours
    // rather than flashing the map empty on every intermediate slider value.
    if (!active.frame) return;
    if (layer === "flash_flood" && raudalMode === "depth") {
      emptyLayerNote = "";
    } else {
      const maxVal = arrayMax(active.values);
      emptyLayerNote = maxVal < 10 ? (EMPTY_LAYER_LABELS[layer] || "") : "";
    }
    const frameStamp = active.frame._stamp ?? `${data?.meta?.generated_utc || ""}:${activeHour}`;
    const contourKey = `${frameStamp}|${domain}|${layer}|${windMode}|${rainMode}|${stormMode}|${raudalMode}`;
    if (contourKey === lastContourKey) return;
    lastContourKey = contourKey;
    const contour = contourSpec(active.frame, active.grid, active.values);
    const drawn = contour
      ? extractContours(contour.values, active.grid, contour.levels)
      : EMPTY_CONTOURS;
    map.getSource("alert-polygons")?.setData(drawn.lines);
    map.getSource("alert-contour-label-points")?.setData(drawn.labels);
  }

  /**
   * Physical thresholds that get contour lines and numeric labels. They are a
   * redundant, colour-blind-safe encoding of the raster: the line labels carry
   * the units, so the map does not depend on hue alone.
   */
  function contourSpec(frame, grid, presetValues = null) {
    if (!frame) return null;
    if (layer === "threat") {
      const values = presetValues && presetValues.length === grid.nx * grid.ny
        ? presetValues
        : hazardIndex(frame, grid);
      return {
        values,
        levels: [
          { thr: 30, label: "Moderado 30", color: "#facc15", width: 1.7 },
          { thr: 55, label: "Alto 55", color: "#f97316", width: 2.2 },
          { thr: 75, label: "Muy alto 75", color: "#ef4444", width: 2.6 },
        ],
      };
    }
    if (layer === "rain" && rainMode === "rate" && isNumericArray(frame.rain_mmh)) {
      return {
        values: frame.rain_mmh,
        levels: [
          { thr: 10, label: "10 mm/h", color: "#60a5fa", width: 1.4 },
          { thr: 25, label: "25 mm/h", color: "#f97316", width: 1.8 },
          { thr: 50, label: "50 mm/h", color: "#ef4444", width: 2.2 },
        ],
      };
    }
    if (layer === "rain" && rainMode !== "rate" && isNumericArray(frame.rain)) {
      return {
        values: frame.rain,
        levels: [
          { thr: 30, label: "Lluvia 30%", color: "#60a5fa", width: 1.5 },
          { thr: 60, label: "Lluvia 60%", color: "#2563eb", width: 2.0 },
        ],
      };
    }
    if (layer === "storm" && stormMode === "cape" && isNumericArray(frame.cape_jkg)) {
      return {
        values: frame.cape_jkg,
        levels: [
          { thr: 1500, label: "1500 J/kg", color: "#f97316", width: 1.4 },
          { thr: 3000, label: "3000 J/kg", color: "#ef4444", width: 1.8 },
          { thr: 4500, label: "4500 J/kg", color: "#b91c1c", width: 2.2 },
        ],
      };
    }
    if (layer === "storm" && stormMode !== "cape" && isNumericArray(frame.storm)) {
      return {
        values: frame.storm,
        levels: [
          { thr: 30, label: "Tormenta 30%", color: "#fbbf24", width: 1.5 },
          { thr: 60, label: "Tormenta 60%", color: "#ef4444", width: 2.0 },
        ],
      };
    }
    if (layer === "hail_proxy" && isNumericArray(frame.hail_proxy)) {
      return {
        values: frame.hail_proxy,
        levels: [
          { thr: 30, label: "Granizo 30%", color: "#c084fc", width: 1.6 },
          { thr: 60, label: "Granizo 60%", color: "#e879f9", width: 2.1 },
        ],
      };
    }
    if (layer === "wind_gust" && windMode === "speed" && isNumericArray(frame.gust_kmh)) {
      return {
        values: frame.gust_kmh,
        levels: [
          { thr: 40, label: "40 km/h", color: "#facc15", width: 1.5 },
          { thr: 60, label: "60 km/h", color: "#f97316", width: 1.9 },
          { thr: 80, label: "80 km/h", color: "#e11d48", width: 2.3 },
        ],
      };
    }
    return null;
  }

  function valuesForLayer(frame, layerKey, grid) {
    if (!frame) return [];
    if (layerKey === "threat") return hazardIndex(frame, grid);
    if (layerKey === "wind_gust" && windMode === "speed") return frame.gust_kmh || frame.wind_gust;
    if (layerKey === "rain" && rainMode === "rate") {
      return severityArray(frame.rain_mmh, RAIN_THRESHOLDS);
    }
    if (layerKey === "storm" && stormMode === "cape") {
      return severityArray(frame.cape_jkg, CAPE_THRESHOLDS);
    }
    if (layerKey === "flash_flood" && raudalMode === "depth") {
      return new Array((grid?.nx || 0) * (grid?.ny || 0)).fill(0);
    }
    return frame[layerKey];
  }

  function rasterMode() {
    if (layer === "wind_gust" && windMode === "speed") return "speed";
    if (
      (layer === "rain" && rainMode === "rate") ||
      (layer === "storm" && stormMode === "cape") ||
      (layer === "flash_flood" && raudalMode === "depth")
    ) {
      return "severity";
    }
    return "hazard";
  }

  /**
   * Active raster for the map. The short-range nowcast override takes
   * precedence over the hourly MVP grid when the user selects minute mode.
   */
  function currentGridValues() {
    if (nowcast?.grid && isNumericArray(nowcast.values)) {
      return { grid: nowcast.grid, values: nowcast.values };
    }
    const { grid, frame } = getRenderGridForDomain(data, activeHour, domain);
    if (!frame) return { grid, frame: null, values: [] };
    return { grid, frame, values: valuesForLayer(frame, layer, grid) };
  }

  // Domain-specific layers: South America always paints the macro grid, while
  // the high-resolution Paraguay grid is overlaid on top when available.
  function gridValuesFor(domainKey) {
    const { grid, frame } = getRenderGridForDomain(data, activeHour, domainKey);
    if (!grid || !frame) return null;
    return { grid, frame, values: valuesForLayer(frame, layer, grid) };
  }

  /**
   * Add or refresh the GOES layers. The availability flags are fetched
   * asynchronously, so the layers may arrive after the base style is ready.
   */
  function addGoesLayers() {
    if (!map || !map.isStyleLoaded()) return;
    const firstLabel = (map.getStyle().layers || []).find((l) => l.type === "symbol")?.id;
    const coordinates = [[-82.0, 13.0], [-34.0, 13.0], [-34.0, -56.0], [-82.0, -56.0]];

    // Load the C13 PNG lazily: when the satellite overlay is off, adding an
    // image source would still download ~200 kB and delay the first map paint.
    if (satIrAvailable && satVisible) {
      const irUrl = satFrameUrl || `/api/goes/c13.png?v=${encodeURIComponent(satIrVersion)}`;
      const irKey = satFrameUrl || satIrVersion;
      if (!map.getSource("goes19-ir")) {
        map.addSource("goes19-ir", { type: "image", url: irUrl, coordinates });
        map.addLayer(
          {
            id: "goes19-ir-layer",
            type: "raster",
            source: "goes19-ir",
            layout: { visibility: satVisible ? "visible" : "none" },
            paint: { "raster-opacity": 1.0, "raster-resampling": "linear" },
          },
          firstLabel
        );
        appliedSatVersion = irKey;
      } else if (irKey && irKey !== appliedSatVersion) {
        map.getSource("goes19-ir").updateImage({ url: irUrl, coordinates });
        appliedSatVersion = irKey;
      }
    }

    if (satGlmAvailable) {
      const glmFeatures = (glmMeta?.flashes || []).map(([lon, lat]) => ({
        type: "Feature",
        geometry: { type: "Point", coordinates: [lon, lat] },
        properties: {},
      }));
      if (!map.getSource("goes19-glm")) {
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
        appliedGlmCount = glmFeatures.length;
      } else if (glmFeatures.length !== appliedGlmCount) {
        map.getSource("goes19-glm").setData({ type: "FeatureCollection", features: glmFeatures });
        appliedGlmCount = glmFeatures.length;
      }
    }

    const vis = satVisible ? "visible" : "none";
    for (const id of ["goes19-ir-layer", "goes19-glm-layer"]) {
      if (map.getLayer(id)) map.setLayoutProperty(id, "visibility", vis);
    }
    if (map.getLayer("goes19-ir-layer")) {
      const clampedOpacity = Math.max(0.4, Math.min(1, Number(satOpacity) || 1));
      map.setPaintProperty("goes19-ir-layer", "raster-opacity", clampedOpacity);
    }
    if (map.getLayer("goes19-glm-layer")) {
      map.setPaintProperty("goes19-glm-layer", "circle-opacity", satIsLatest ? 0.9 : 0.22);
      map.setPaintProperty("goes19-glm-layer", "circle-stroke-opacity", satIsLatest ? 1.0 : 0.25);
    }
    if (map.getLayer("py-departments-line")) {
      map.setPaintProperty("py-departments-line", "line-opacity", satVisible ? 0.56 : 0.26);
      map.setPaintProperty("py-departments-line", "line-width", satVisible ? 0.9 : 0.6);
      map.setPaintProperty("py-departments-line", "line-color", satVisible ? "#e2e8f0" : "#94a3b8");
    }
    if (map.getLayer("py-border-line")) {
      map.setPaintProperty("py-border-line", "line-opacity", satVisible ? 0.95 : 0.72);
      map.setPaintProperty("py-border-line", "line-width", satVisible ? 2.0 : 1.5);
      map.setPaintProperty("py-border-line", "line-color", satVisible ? "#f8fafc" : "#cbd5e1");
    }
    map.triggerRepaint();
  }

  function nowcastAt(lon, lat) {
    // The street kernel always sees the short-range nowcast field, even in
    // hourly mode; the minute timeline only changes which raster is drawn.
    const field = raudalNowcast || nowcast;
    if (!field?.grid || !isNumericArray(field.values)) return 0;
    return sampleGridValue(field.values, field.grid, lon, lat);
  }

  function sampleLocalSusceptibility(lon, lat) {
    const grid = localSusceptibility;
    if (!grid || !Array.isArray(grid.weight) || !Array.isArray(grid.bbox)) return null;
    const [w, s, e, n] = grid.bbox;
    if (!Number.isFinite(lon) || !Number.isFinite(lat)) return null;
    if (lon < w || lon > e || lat < s || lat > n) return null;
    const nx = Number(grid.nx);
    const ny = Number(grid.ny);
    if (!(nx > 0) || !(ny > 0)) return null;
    const ix = Math.min(nx - 1, Math.max(0, Math.floor(((lon - w) / (e - w)) * nx)));
    const iy = Math.min(ny - 1, Math.max(0, Math.floor(((n - lat) / (n - s)) * ny)));
    const raw = grid.weight[iy * nx + ix];
    if (raw == null) return null;
    const value = Number(raw);
    return Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : null;
  }

  async function loadPilotData() {
    if (pilotData || pilotLoading) return;
    pilotLoading = true;
    try {
      const [mainRes, metroRes, susRes] = await Promise.allSettled([
        fetch("/data/raudal_pilot_segments.geojson"),
        fetch("/data/raudal_gran_asuncion_segments.geojson"),
        fetch("/data/raudal_susceptibility_gran_asuncion.json"),
      ]);
      const features = [];
      if (mainRes.status === "fulfilled" && mainRes.value.ok) {
        const payload = await mainRes.value.json();
        features.push(...(payload.features || []));
      }
      if (metroRes.status === "fulfilled" && metroRes.value.ok) {
        const payload = await metroRes.value.json();
        features.push(...(payload.features || []));
      }
      if (susRes.status === "fulfilled" && susRes.value.ok) {
        localSusceptibility = await susRes.value.json();
      }
      if (features.length) {
        pilotData = { type: "FeatureCollection", features };
        if (map?.getSource("raudal-pilot")) {
          map.getSource("raudal-pilot").setData(pilotData);
          refreshPilotDynamic();
        }
      }
    } catch {
      /* optional layer */
    } finally {
      pilotLoading = false;
    }
  }

  function refreshPilotDynamic() {
    if (!map || !map.getSource("raudal-pilot")) return;
    if (!pilotData) {
      if (layer === "flash_flood") void loadPilotData();
      return;
    }
    applyPilotKernel(pilotData.features, {
      stations: liveSnapshot?.stations || [],
      reports: reports || [],
      nowcastAt,
      nowcastWeightMmH: 20,
      durationMin: 60,
      susceptibilityAt: sampleLocalSusceptibility,
    });
    map.getSource("raudal-pilot").setData(pilotData);
  }

  function refreshCitizenReports() {
    if (!map || !map.getSource("citizen-reports")) return;
    const features = reportsVisible ? (reports || []).filter(
      (r) => Number.isFinite(Number(r.approx_lon)) && Number.isFinite(Number(r.approx_lat)),
    ).map((r) => ({
      type: "Feature",
      geometry: { type: "Point", coordinates: [Number(r.approx_lon), Number(r.approx_lat)] },
      properties: r,
    })) : [];
    map.getSource("citizen-reports").setData({ type: "FeatureCollection", features });
  }

  function refreshRaudalTrail() {
    if (!map || !map.getSource("raudal-trail")) return;
    const data =
      raudalTrail && Array.isArray(raudalTrail.features)
        ? raudalTrail
        : { type: "FeatureCollection", features: [] };
    map.getSource("raudal-trail").setData(data);
  }

  function addWeatherLayers() {
    if (!map || (!data && !nowcast) || map.getLayer("hazard-raster-layer")) {
      if (map && (data || nowcast)) syncPicked(pickedPoint);
      return;
    }
    layersReady = false;
    map.resize();
    const initial = gridValuesFor("focus_py") || gridValuesFor("macro_sa");
    if (!initial) return;
    lastMacroRenderKey = "";
    lastNowcastRenderRef = null;
    lastNowcastOptionsKey = "";
    lastContourKey = "";
    appliedRasterVisibility = "";
    renderedMacroOnce = false;
    const mode = rasterMode();
    const [w, s, e, n] = initial.grid.bbox;
    const styleLayers = map.getStyle().layers || [];
    const firstLabel = styleLayers.find((l) => l.type === "symbol")?.id;

    // The focus canvas is hidden until the 0-60 min nowcast is active, so defer
    // its first full-grid rasterization; create the source with a blank canvas.
    map.addSource("hazard-raster", {
      type: "canvas",
      canvas: focusRasterCanvas,
      animate: false,
      coordinates: [[w, n], [e, n], [e, s], [w, s]],
    });
    map.addLayer(
      {
        id: "hazard-raster-layer",
        type: "raster",
        source: "hazard-raster",
        layout: { visibility: "none" },
        paint: { "raster-opacity": 0.82, "raster-resampling": "linear", "raster-fade-duration": 0 },
      },
      firstLabel
    );

    // Seamless South America raster (uniform across Paraguay and neighbours).
    const macro = gridValuesFor("macro_sa") || initial;
    if (macro) {
      const [mw, ms, me, mn] = macro.grid.bbox;
      renderGridToCanvas(macroRasterCanvas, macro.values, macro.grid, {
        fullField: true,
        mode,
        layer,
      });
      lastMacroRenderKey = frameRenderKey(macro.frame, "macro_sa", "macro");
      renderedMacroOnce = true;
      appliedRasterVisibility = "macro";
      map.addSource("hazard-raster-macro", {
        type: "canvas",
        canvas: macroRasterCanvas,
        animate: false,
        coordinates: [[mw, mn], [me, mn], [me, ms], [mw, ms]],
      });
      map.addLayer(
        {
          id: "hazard-raster-macro-layer",
          type: "raster",
          source: "hazard-raster-macro",
          paint: { "raster-opacity": 0.82, "raster-resampling": "linear", "raster-fade-duration": 0 },
        },
        "hazard-raster-layer"
      );
    }

    // Live GOES-19 ABI C13 Infrared Satellite PNG + GLM Lightning Flashes are
    // added by addGoesLayers(), which also runs when the asynchronous GOES
    // availability flags arrive after the base style.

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

    map.addSource("aedes-adm1", {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
    });
    map.addLayer(
      {
        id: "aedes-adm1-fill",
        type: "fill",
        source: "aedes-adm1",
        layout: { visibility: aedesVisible ? "visible" : "none" },
        paint: {
          "fill-color": [
            "match",
            ["get", "phase"],
            "lavado",
            "#38bdf8",
            "eclosion",
            [
              "interpolate",
              ["linear"],
              ["get", "priority_score"],
              0.15,
              "#4c1d95",
              0.55,
              "#9333ea",
              0.9,
              "#f59e0b",
            ],
            "#1e293b",
          ],
          "fill-opacity": [
            "match",
            ["get", "phase"],
            "baja_presion",
            0.22,
            0.52,
          ],
        },
      },
      firstLabel
    );
    map.addLayer(
      {
        id: "aedes-adm1-line",
        type: "line",
        source: "aedes-adm1",
        layout: { visibility: aedesVisible ? "visible" : "none" },
        paint: {
          "line-color": "#e2e8f0",
          "line-width": 1.1,
          "line-opacity": 0.65,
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
      "line-color": "#94a3b8",
      "line-width": 5,
      "line-opacity": 0.07,
      "line-blur": 4,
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
      "line-color": "#cbd5e1",
      "line-width": 1.5,
      "line-opacity": 0.72,
    },
      },
      firstLabel
    );

    const initialActive = currentGridValues();
    const contourSource = initialActive.frame ? initialActive : initial;
    const contourValues = initialActive.frame ? initialActive.values : null;
    const initialContour = contourSpec(contourSource.frame, contourSource.grid, contourValues);
    const initialDrawn = initialContour
      ? extractContours(initialContour.values, contourSource.grid, initialContour.levels)
      : EMPTY_CONTOURS;
    if (contourSource.frame) {
      const stamp = contourSource.frame._stamp ?? `${data?.meta?.generated_utc || ""}:${activeHour}`;
      lastContourKey = `${stamp}|${domain}|${layer}|${windMode}|${rainMode}|${stormMode}|${raudalMode}`;
    }
    map.addSource("alert-polygons", {
      type: "geojson",
      data: initialDrawn.lines,
    });
    map.addSource("alert-contour-label-points", {
      type: "geojson",
      data: initialDrawn.labels,
    });
    map.addLayer({
      id: "alert-polygons-line",
      type: "line",
      source: "alert-polygons",
      filter: ["==", ["get", "kind"], "line"],
      layout: { "line-cap": "round", "line-join": "round" },
      paint: {
        "line-color": ["coalesce", ["get", "color"], "#facc15"],
        "line-width": ["coalesce", ["get", "width"], 1.4],
        "line-opacity": 0.9,
      },
    });
    // Numeric labels on the contour lines: the colour-blind-safe redundancy.
    map.addLayer({
      id: "alert-contour-labels",
      type: "symbol",
      source: "alert-contour-label-points",
      minzoom: 4.5,
      layout: {
        "symbol-placement": "point",
        "text-field": ["get", "label"],
        "text-font": ["Noto Sans Regular"],
        "text-size": ["interpolate", ["linear"], ["zoom"], 5, 9, 9, 11.5],
        "text-rotate": ["get", "rotation"],
        "text-rotation-alignment": "viewport",
        "text-padding": 2,
        "text-allow-overlap": false,
        "text-ignore-placement": false,
      },
      paint: {
        "text-color": "#f8fafc",
        "text-halo-color": "rgba(11, 15, 23, 0.95)",
        "text-halo-width": 1.4,
      },
    });

    const stationList =
      liveSnapshot?.stations?.length > 0 ? liveSnapshot.stations : data.stations;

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

    map.addSource("hydro-corridor", {
      type: "geojson",
      data: buildHydroCorridorGeoJson(hydroData, hydroDayOffset),
    });
    map.addLayer({
      id: "hydro-corridor-line",
      type: "line",
      source: "hydro-corridor",
      layout: {
        visibility: hydroVisible ? "visible" : "none",
        "line-cap": "round",
        "line-join": "round",
      },
      paint: {
        "line-color": [
          "match",
          ["get", "status"],
          "crecida_alta",
          "#ef4444",
          "alerta",
          "#f97316",
          "vigilancia",
          "#eab308",
          "#22c55e",
        ],
        "line-width": [
          "interpolate",
          ["linear"],
          ["get", "ratio"],
          1.0,
          3.5,
          2.2,
          8.0,
        ],
        "line-opacity": 0.85,
      },
    });

    map.addSource("hydro-gauges", {
      type: "geojson",
      data: buildHydroGeoJson(hydroData, hydroDayOffset),
    });
    map.addLayer({
      id: "hydro-gauges-ring",
      type: "circle",
      source: "hydro-gauges",
      layout: { visibility: hydroVisible ? "visible" : "none" },
      paint: {
        "circle-radius": [
          "match",
          ["get", "status"],
          "crecida_alta",
          16,
          "alerta",
          14,
          "vigilancia",
          12,
          10,
        ],
        "circle-color": [
          "match",
          ["get", "status"],
          "crecida_alta",
          "#ef4444",
          "alerta",
          "#f97316",
          "vigilancia",
          "#eab308",
          "#22c55e",
        ],
        "circle-opacity": 0.25,
      },
    });
    map.addLayer({
      id: "hydro-gauges-circle",
      type: "circle",
      source: "hydro-gauges",
      layout: { visibility: hydroVisible ? "visible" : "none" },
      paint: {
        "circle-radius": 8,
        "circle-color": [
          "match",
          ["get", "status"],
          "crecida_alta",
          "#ef4444",
          "alerta",
          "#f97316",
          "vigilancia",
          "#eab308",
          "#22c55e",
        ],
        "circle-stroke-width": 2,
        "circle-stroke-color": "#0b0f17",
      },
    });
    map.addLayer({
      id: "hydro-gauges-label",
      type: "symbol",
      source: "hydro-gauges",
      layout: {
        visibility: hydroVisible ? "visible" : "none",
        "text-field": ["concat", ["get", "glyph"], " ", ["get", "name"]],
        "text-font": ["Noto Sans Regular"],
        "text-size": 11,
        "text-offset": [0, 1.3],
        "text-anchor": "top",
      },
      paint: {
        "text-color": "#f8fafc",
        "text-halo-color": "#0b0f17",
        "text-halo-width": 1.5,
      },
    });

    if (!handlersBound) {
      map.on("click", "aedes-adm1-fill", (ev) => {
        if (!aedesVisible) return;
        ev.originalEvent.stopPropagation();
        const deptName = ev.features[0].properties?.department || "";
        const match = (weathernextData?.departments || []).find(
          (d) => normDept(d.department) === normDept(deptName)
        );
        if (match) onSelectAedes(match);
      });
      map.on("click", "hydro-gauges-circle", (ev) => {
        ev.originalEvent.stopPropagation();
        const gid = ev.features[0].properties?.id || "";
        const match = (hydroData?.gauges || []).find((g) => g.id === gid);
        if (match) onSelectHydro(match);
      });
      map.on("mouseenter", "hydro-gauges-circle", () => {
        map.getCanvas().style.cursor = "pointer";
      });
      map.on("mouseleave", "hydro-gauges-circle", () => {
        map.getCanvas().style.cursor = "";
      });
      map.on("click", "stations-circle", (ev) => {
        if (!stationsVisible) return;
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        emitPick(Number(p.lon), Number(p.lat), `${p.id} — ${p.name}`, p);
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
        emitPick(Number(p.lon), Number(p.lat), `🌊 Punto Raudal: ${p.name}`);
      });
    }

    // Street-level diagnostic layer ported from Raudales_AMA_PY. It is only
    // shown with the raudal layer and is explicitly not part of the national
    // hazard engine.
    map.addSource("raudal-pilot", {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
    });
    map.addLayer({
      id: "raudal-pilot-line",
      type: "line",
      source: "raudal-pilot",
      minzoom: 10.5,
      layout: {
        visibility: layer === "flash_flood" && raudalMode === "risk" ? "visible" : "none",
        "line-cap": "round",
        "line-join": "round",
      },
      paint: {
        "line-color": [
          "case",
          ["<=", ["coalesce", ["get", "dynamic_risk"], 0], 0], "#0ea5e9",
          ["interpolate", ["linear"], ["coalesce", ["get", "dynamic_risk"], 0],
            1, "#0ea5e9", 30, "#eab308", 55, "#f97316", 75, "#ef4444"],
        ],
        "line-width": [
          "case",
          ["<=", ["coalesce", ["get", "dynamic_risk"], 0], 0],
          0.8,
          ["interpolate", ["linear"], ["coalesce", ["get", "dynamic_risk"], 0],
            1, 1.2, 75, 4.2],
        ],
        "line-opacity": [
          "case",
          ["<=", ["coalesce", ["get", "dynamic_risk"], 0], 0],
          0.10,
          0.9,
        ],
      },
    });
    map.addLayer({
      id: "raudal-pilot-depth",
      type: "line",
      source: "raudal-pilot",
      minzoom: 10.5,
      layout: {
        visibility: layer === "flash_flood" && raudalMode === "depth" ? "visible" : "none",
        "line-cap": "round",
        "line-join": "round",
      },
      paint: {
        "line-color": [
          "interpolate", ["linear"], ["coalesce", ["get", "depth_m"], 0],
          0, "#22c55e", 0.1, "#eab308", 0.3, "#f97316", 0.5, "#ef4444", 1.0, "#b91c1c",
        ],
        "line-width": [
          "interpolate", ["linear"], ["coalesce", ["get", "depth_m"], 0],
          0, 1.2, 1.0, 4.5,
        ],
        "line-opacity": 0.9,
      },
    });
    map.addSource("raudal-sen", {
      type: "geojson",
      data: "/data/raudal_sen_points.geojson",
    });
    map.addLayer({
      id: "raudal-sen-circle",
      type: "circle",
      source: "raudal-sen",
      minzoom: 9.5,
      layout: { visibility: layer === "flash_flood" && raudalPointsVisible ? "visible" : "none" },
      paint: {
        "circle-radius": 5.5,
        "circle-color": "#ef4444",
        "circle-stroke-width": 2,
        "circle-stroke-color": "#0b0f17",
      },
    });
    map.addSource("raudal-facilities", {
      type: "geojson",
      data: "/data/raudal_facilities.geojson",
    });
    map.addLayer({
      id: "raudal-facilities-circle",
      type: "circle",
      source: "raudal-facilities",
      minzoom: 11.5,
      layout: { visibility: layer === "flash_flood" && raudalPointsVisible ? "visible" : "none" },
      paint: {
        "circle-radius": 3.2,
        "circle-color": [
          "match", ["get", "category"],
          "health", "#f472b6",
          "education", "#a78bfa",
          "energy", "#facc15",
          "#94a3b8",
        ],
        "circle-stroke-width": 1,
        "circle-stroke-color": "#0b0f17",
      },
    });
    map.addSource("citizen-reports", {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
    });
    map.addLayer({
      id: "citizen-reports-circle",
      type: "circle",
      source: "citizen-reports",
      layout: { visibility: layer === "flash_flood" ? "visible" : "none" },
      paint: {
        "circle-radius": 6,
        "circle-color": [
          "match", ["get", "hazard"],
          "raudal", "#f97316",
          "granizo", "#a78bfa",
          "viento_fuerte", "#38bdf8",
          "#94a3b8",
        ],
        "circle-stroke-width": 2,
        "circle-stroke-color": "#ffffff",
        "circle-opacity": 0.9,
      },
    });
    // 90-minute observed raudal trail (recent gauge bursts + citizen raudal
    // reports). Drawn as a translucent halo that fades with age so a signal is
    // not lost when the raster changes between polls or model cycles.
    map.addSource("raudal-trail", {
      type: "geojson",
      data: raudalTrail || { type: "FeatureCollection", features: [] },
    });
    map.addLayer({
      id: "raudal-trail-halo",
      type: "circle",
      source: "raudal-trail",
      minzoom: 8,
      layout: { visibility: layer === "flash_flood" ? "visible" : "none" },
      paint: {
        "circle-radius": ["interpolate", ["linear"], ["get", "age_min"], 0, 18, 90, 10],
        "circle-color": ["match", ["get", "kind"], "station", "#38bdf8", "#f97316"],
        "circle-opacity": ["interpolate", ["linear"], ["get", "age_min"], 0, 0.12, 90, 0.03],
        "circle-stroke-width": 2,
        "circle-stroke-color": ["match", ["get", "kind"], "station", "#f97316", "#38bdf8"],
        "circle-stroke-opacity": ["interpolate", ["linear"], ["get", "age_min"], 0, 0.9, 90, 0.32],
      },
    });
    map.addLayer({
      id: "raudal-trail-dot",
      type: "circle",
      source: "raudal-trail",
      minzoom: 8,
      layout: { visibility: layer === "flash_flood" ? "visible" : "none" },
      paint: {
        "circle-radius": 3.5,
        "circle-color": ["match", ["get", "kind"], "station", "#f97316", "#38bdf8"],
        "circle-stroke-width": 1,
        "circle-stroke-color": "#0b0f17",
        "circle-opacity": ["interpolate", ["linear"], ["get", "age_min"], 0, 1, 90, 0.45],
      },
    });
    if (!handlersBound) {
      map.on("click", "raudal-pilot-line", (ev) => {
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        const [lon, lat] = ev.lngLat.toArray();
        emitPick(
          lon, lat,
          `🌊 ${p.basin || "Mburicaó"} · ${Math.round(Number(p.population) || 0)} hab · CN ${p.cn ?? "—"}`,
          p,
        );
      });
      map.on("click", "raudal-pilot-depth", (ev) => {
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        const [lon, lat] = ev.lngLat.toArray();
        emitPick(
          lon, lat,
          `🌊 ${p.basin || "Mburicaó"} · profundidad ${Number(p.depth_m || 0).toFixed(2)} m`,
          p,
        );
      });
      map.on("click", "raudal-sen-circle", (ev) => {
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        const [lon, lat] = ev.lngLat.toArray();
        emitPick(lon, lat, `⚠️ Punto crítico SEN: ${p.name}`, p);
      });
      map.on("click", "raudal-facilities-circle", (ev) => {
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        const [lon, lat] = ev.lngLat.toArray();
        emitPick(lon, lat, `${p.category === "health" ? "🏥" : p.category === "energy" ? "⚡" : "🏫"} ${p.name || "Facilidad crítica"}`, p);
      });
      map.on("click", "citizen-reports-circle", (ev) => {
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        const [lon, lat] = ev.lngLat.toArray();
        emitPick(lon, lat, `📣 Reporte: ${p.hazard || "evento"} · ${p.locality || p.dept_id || ""}`, p);
      });
      map.on("click", "raudal-trail-dot", (ev) => {
        ev.originalEvent.stopPropagation();
        const p = ev.features[0].properties;
        const [lon, lat] = ev.lngLat.toArray();
        emitPick(
          lon,
          lat,
          `🕒 Estela de raudal: ${p.label || "señal reciente"} · hace ${p.age_min ?? 0} min`,
          p
        );
      });

      // Hover explanations for the street-level diagnostic layers. They describe
      // what the feature is; they never assert an impact or an alert.
      hoverPopup = new maplibregl.Popup({
        closeButton: false,
        closeOnClick: false,
        offset: 12,
        className: "ara-hover",
      });
      const categoryLabel = {
        health: "Salud",
        education: "Educación",
        energy: "Energía",
      };
      const tooltips = [
        {
          id: "stations-circle",
          html: (p) => {
            const sev =
              p.severity === "storm"
                ? "Tormenta detectada"
                : p.severity === "rain"
                  ? "Lluvia detectada"
                  : "Sin fenómeno severo";
            const bits = [];
            const temp = Number(p.temp_c);
            if (Number.isFinite(temp)) bits.push(`Temp ${temp.toFixed(1)} °C`);
            const gust = Number(p.gust_kmh);
            const wind = Number(p.wind_kmh);
            if (Number.isFinite(gust)) bits.push(`Ráfaga ${Math.round(gust)} km/h`);
            else if (Number.isFinite(wind)) bits.push(`Viento ${Math.round(wind)} km/h`);
            const precip = Number(p.precip_mm);
            if (Number.isFinite(precip) && precip > 0) bits.push(`Lluvia ${precip.toFixed(1)} mm`);
            const src =
              p.source === "DMH_EMA"
                ? "EMA DMH"
                : p.source === "METAR"
                  ? "METAR/ASOS"
                  : p.source === "OMBG_UNA"
                    ? "OMBG-UNA"
                    : p.source || "";
            return (
              `<strong>📍 Estación meteorológica</strong><br>` +
              `${escapeHtml(p.id || "")} · ${escapeHtml(p.name || "")}<br>` +
              `<span>${escapeHtml(sev)}${bits.length ? ` · ${escapeHtml(bits.join(" · "))}` : ""}` +
              `${src ? ` · ${escapeHtml(src)}` : ""} · observación en vivo, no pronóstico</span>`
            );
          },
        },
        {
          id: "hydro-gauges-circle",
          html: (p) => {
            const statusText =
              {
                crecida_alta: "Crecida alta",
                alerta: "Alerta",
                vigilancia: "Vigilancia",
                normal: "Normal",
              }[p.status] ||
              p.status ||
              "Sin estado";
            const discharge = Number(p.discharge_m3s);
            const ratio = Number(p.anomaly_ratio);
            const bits = [];
            if (Number.isFinite(discharge)) bits.push(`caudal ${Math.round(discharge)} m³/s`);
            if (Number.isFinite(ratio)) bits.push(`${ratio.toFixed(1)}× lo normal`);
            return (
              `<strong>🌊 Estación fluvial</strong><br>` +
              `${escapeHtml(p.name || p.id || "")}<br>` +
              `<span>${escapeHtml(p.river || "Río")} · ${escapeHtml(statusText)}` +
              `${bits.length ? ` · ${escapeHtml(bits.join(" · "))}` : ""} · nivel de río, no aviso oficial</span>`
            );
          },
        },
        {
          id: "raudals-circle",
          html: (p) =>
            `<strong>🌊 Ancla de raudal</strong><br>${escapeHtml(p.name || p.id)}<br>` +
            `<span>Punto histórico de referencia · no es un aviso</span>`,
        },
        {
          id: "raudal-sen-circle",
          html: (p) =>
            `<strong>⚠️ Punto crítico SEN</strong><br>${escapeHtml(p.name)}<br>` +
            `<span>${escapeHtml(p.municipality || "Paraguay")} · ${escapeHtml(p.verified || "sin verificar")}` +
            ` · referencia preventiva, no evento observado</span>`,
        },
        {
          id: "raudal-facilities-circle",
          html: (p) =>
            `<strong>${p.category === "health" ? "🏥" : p.category === "energy" ? "⚡" : "🏫"} Facilidad crítica</strong><br>` +
            `${escapeHtml(p.name || "Sin nombre")}<br>` +
            `<span>${escapeHtml(categoryLabel[p.category] || p.category || "otra")} · exposición, no inundación</span>`,
        },
        {
          id: "citizen-reports-circle",
          html: (p) =>
            `<strong>📣 Reporte ciudadano</strong><br>` +
            `${escapeHtml(p.hazard || "evento")} · ${escapeHtml(p.severity || "sin severidad")}<br>` +
            `<span>${escapeHtml(p.locality || p.dept_id || "")} · observación moderada, no pronóstico</span>`,
        },
        {
          id: "raudal-pilot-line",
          html: (p) =>
            `<strong>🌊 Calle piloto</strong><br>` +
            `${escapeHtml(p.name ? `${p.name} · ${p.basin || "Gran Asunción"}` : (p.basin || "Mburicaó"))} · CN ${escapeHtml(p.cn_ajustado ?? p.cn ?? "—")}<br>` +
            `<span>${p.hand_m != null ? `HAND ${Number(p.hand_m).toFixed(1)} m · ` : ""}` +
            `${p.twi != null ? `TWI ${Number(p.twi).toFixed(1)} · ` : ""}` +
            `${p.upstream_area_ha != null ? `cuenca ${Math.round(Number(p.upstream_area_ha))} ha · ` : ""}` +
            `riesgo ${escapeHtml(p.dynamic_risk ?? 0)}/100 · prof. ${escapeHtml(p.depth_m ?? 0)} m` +
            `${p.susceptibility != null ? ` · susc. local ${Math.round(Number(p.susceptibility) * 100)}%` : ""}` +
            ` · ${escapeHtml(p.dynamic_source || "sin fuente")} · diagnóstico 1D, no calibrado</span>`,
        },
        {
          id: "raudal-trail-dot",
          html: (p) =>
            `<strong>🕒 Estela reciente de raudal</strong><br>` +
            `${escapeHtml(p.label || "Señal observada")} · ${escapeHtml(p.value_text || "")}<br>` +
            `<span>hace ${escapeHtml(p.age_min ?? 0)} min · ` +
            `${p.kind === "station" ? "observado por estación" : "reporte ciudadano"} · no es pronóstico</span>`,
        },
        {
          id: "raudal-pilot-depth",
          html: (p) =>
            `<strong>🌊 Profundidad de calle</strong><br>` +
            `${escapeHtml(p.basin || "Mburicaó")} · ${escapeHtml(Number(p.depth_m || 0).toFixed(2))} m<br>` +
            `<span>${escapeHtml(p.dynamic_source || "sin fuente")} · diagnóstico 1D, no calibrado</span>`,
        },
        {
          id: "eta-vectors-line",
          html: (p) =>
            `<strong>🌩 Vector de tormenta</strong><br>` +
            `${escapeHtml(p.eta || "desplazamiento estimado")}<br>` +
            `<span>${escapeHtml(p.origin || "origen no disponible")}<br>` +
            `Movimiento del núcleo, no velocidad del viento · no es un aviso</span>`,
        },
        {
          id: "eta-vectors-label",
          html: (p) =>
            `<strong>🌩 Vector de tormenta</strong><br>` +
            `${escapeHtml(p.eta || "desplazamiento estimado")}<br>` +
            `<span>${escapeHtml(p.origin || "origen no disponible")}<br>` +
            `Movimiento del núcleo, no velocidad del viento · no es un aviso</span>`,
        },
      ];
      for (const tip of tooltips) {
        map.on("mousemove", tip.id, (ev) => {
          map.getCanvas().style.cursor = "pointer";
          const p = ev.features?.[0]?.properties || {};
          hoverPopup.setLngLat(ev.lngLat).setHTML(tip.html(p)).addTo(map);
        });
        map.on("mouseleave", tip.id, () => {
          map.getCanvas().style.cursor = "";
          hoverPopup.remove();
        });
      }
    }

    map.addSource("picked-ring", {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
    });

    // Live storm ETA trajectory vectors (Phase 2 cell tracking)
    const friendlyStation = (s) =>
      s.replace("SGAS", "Asunción").replace("SGES", "Ciudad del Este").replace("SARE", "Resistencia");
    const demoMode = data?.meta?.data_mode === "demo_fallback";
    const etaFeatures = (data.eta_vectors || [])
      .filter((v) => demoMode || v.motion_source !== "demo")
      .flatMap((v) => [
      {
        type: "Feature",
        properties: {
          label: friendlyStation(v.eta_label),
          eta: v.eta_label,
          origin: v.origin_label,
          source: v.motion_source,
        },
        geometry: { type: "LineString", coordinates: [[v.lon0, v.lat0], [v.lon1, v.lat1]] },
      },
      {
        type: "Feature",
        properties: {
          label: friendlyStation(v.eta_label),
          eta: v.eta_label,
          origin: v.origin_label,
          source: v.motion_source,
        },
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
      let lastHoverAt = 0;
      map.on("mousemove", (ev) => {
        const now = performance.now();
        if (now - lastHoverAt < 65) return;
        lastHoverAt = now;
        onHover({
          lon: ev.lngLat.lng,
          lat: ev.lngLat.lat,
          x: ev.originalEvent?.clientX ?? ev.point?.x ?? null,
          y: ev.originalEvent?.clientY ?? ev.point?.y ?? null,
        });
      });
      map.on("mouseleave", () => onHover(null));
      map.on("dragstart", () => onMapInteract());
      map.on("zoomstart", (ev) => {
        if (ev?.originalEvent) onMapInteract();
      });
      map.on("rotatestart", (ev) => {
        if (ev?.originalEvent) onMapInteract();
      });
      map.on("wheel", () => onMapInteract());
      map.on("click", (ev) => {
        onMapInteract();
        const layers = [
          "stations-circle",
          "hydro-gauges-circle",
          ...(aedesVisible ? ["aedes-adm1-fill"] : []),
          "raudals-circle",
          "raudal-sen-circle",
          "raudal-facilities-circle",
          "citizen-reports-circle",
          "raudal-trail-dot",
        ].filter((id) => map.getLayer(id));
        const feats = map.queryRenderedFeatures(ev.point, { layers });
        if (feats.length > 0) return;
        const { lng, lat } = ev.lngLat;
        emitPick(lng, lat, nearestDeptLabel(lng, lat), null, true);
      });
      handlersBound = true;
    }

    layersReady = true;
    refreshPilotDynamic();
    refreshCitizenReports();
    refreshRaudalTrail();
    refreshAedesLayer();
    refreshHydroLayer();
    addGoesLayers();
    syncPicked(pickedPoint);
    if (pendingView) {
      const next = pendingView;
      pendingView = null;
      map.flyTo({ center: [next.lon, next.lat], zoom: next.zoom });
    }
  }

  function boostLabelContrast() {
    if (!map) return;
    try {
      for (const layer of map.getStyle().layers || []) {
        if (layer.type !== "symbol") continue;
        try {
          const isPrimary = /(country|state|city|capital)/i.test(layer.id);
          const isSettlement = /(place|town|village|suburb|neighbourhood|quarter|settlement)/i.test(layer.id);
          map.setPaintProperty(layer.id, "text-halo-blur", 0.2);
          if (isPrimary) {
            map.setPaintProperty(layer.id, "text-color", "#f8fafc");
            map.setPaintProperty(layer.id, "text-halo-color", "rgba(11, 15, 23, 0.94)");
            map.setPaintProperty(layer.id, "text-halo-width", [
              "interpolate",
              ["linear"],
              ["zoom"],
              4, 1.2,
              12, 2.0,
            ]);
            map.setPaintProperty(layer.id, "text-opacity", 1);
          } else if (isSettlement) {
            map.setPaintProperty(layer.id, "text-color", [
              "interpolate",
              ["linear"],
              ["zoom"],
              8, "#94a3b8",
              12, "#ffffff",
            ]);
            map.setPaintProperty(layer.id, "text-halo-color", "#0b0f17");
            map.setPaintProperty(layer.id, "text-halo-width", [
              "interpolate",
              ["linear"],
              ["zoom"],
              8, 1.0,
              12, 2.0,
            ]);
            map.setPaintProperty(layer.id, "text-opacity", [
              "interpolate",
              ["linear"],
              ["zoom"],
              6, 0,
              9, 0.55,
              11.5, 1,
            ]);
          } else if (layer.id !== "hydro-gauges-label") {
            // Streets, roads, POIs: hidden far away, crisp white + dark halo when zooming in
            map.setPaintProperty(layer.id, "text-color", "#ffffff");
            map.setPaintProperty(layer.id, "text-halo-color", "#0b0f17");
            map.setPaintProperty(layer.id, "text-halo-width", 2.0);
            map.setPaintProperty(layer.id, "text-opacity", [
              "interpolate",
              ["linear"],
              ["zoom"],
              10.5, 0,
              13, 1,
            ]);
          }
        } catch {
          /* a symbol layer may not expose this paint property */
        }
      }
    } catch {
      /* style not ready */
    }
  }

  function handleStyleReady() {
    if (!map) return;
    mapReady = true;
    map.resize();
    boostLabelContrast();
    addWeatherLayers();
  }

  onMount(async () => {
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
      if (!particlesEnabled || document.hidden) {
        if (!windCleared) {
          ctx.clearRect(0, 0, windCanvas.width, windCanvas.height);
          windCleared = true;
        }
      } else {
        windCleared = false;
        ctx.globalCompositeOperation = "destination-in";
        ctx.fillStyle = "rgba(0, 0, 0, 0.86)";
        ctx.fillRect(0, 0, windCanvas.width, windCanvas.height);
        ctx.globalCompositeOperation = "source-over";
        ctx.strokeStyle = "rgba(255, 255, 255, 0.45)";
        ctx.lineWidth = 1.2;

        const phase = activeHour * 0.25;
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

    // Street-level pilot layer is loaded lazily only when Raudal is selected
    // (refreshPilotDynamic -> loadPilotData); it is ~1.1 MB and not needed on
    // first paint.
    // MapLibre is ~800 kB: load it asynchronously so the shell (search, drawer,
    // text summary) paints before the map engine is parsed on mobile. The
    // decluttered style is fetched in parallel with the module import.
    const cleanStylePromise = loadCleanMapStyle().catch(() => null);
    maplibregl = (await import("maplibre-gl")).default;
    const cleanStyle = await cleanStylePromise;
    map = new maplibregl.Map({
      container: mapContainer,
      style: cleanStyle || MAP_STYLE_URL,
      center: domain === "focus_py" ? [-57.6, -24.5] : [-59.0, -21.0],
      zoom: domain === "focus_py" ? 4.9 : 2.7,
      attributionControl: false,
    });
    map.addControl(new maplibregl.AttributionControl({ compact: true }), "bottom-left");
    // Metric scale above the timeline dock; CSS offsets it below the menu.
    map.addControl(
      new maplibregl.ScaleControl({ maxWidth: 80, unit: "metric" }),
      "top-left"
    );

    let styleFallback = false;

    map.on("load", handleStyleReady);
    map.on("style.load", handleStyleReady);

    // OpenFreeMap's dark style asks for "circle-11" while its sprite ships
    // "circle_11", so MapLibre warns on every render. Draw that one icon
    // ourselves; other missing images still surface as warnings.
    map.on("styleimagemissing", (event) => {
      if (event.id !== "circle-11" || !map || map.hasImage("circle-11")) return;
      const size = 24;
      const canvas = document.createElement("canvas");
      canvas.width = size;
      canvas.height = size;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.beginPath();
      ctx.arc(size / 2, size / 2, 4.5, 0, Math.PI * 2);
      ctx.fillStyle = "#cbd5e1";
      ctx.fill();
      ctx.lineWidth = 1.5;
      ctx.strokeStyle = "rgba(15, 23, 42, 0.85)";
      ctx.stroke();
      map.addImage("circle-11", ctx.getImageData(0, 0, size, size), { pixelRatio: 2 });
    });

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
    if (styleTimer) clearTimeout(styleTimer);
    if (animFrameId) cancelAnimationFrame(animFrameId);
    if (frameUpdateRaf) cancelAnimationFrame(frameUpdateRaf);
    map?.remove();
    map = null;
  });

  // Data arrives asynchronously from App; add the style layers as soon as both
  // the map style and the payload are available.
  $effect(() => {
    void data;
    void nowcast;
    void mapReady;
    if (mapReady && (data || nowcast)) addWeatherLayers();
  });

  // Frame/raster updates are coalesced to one animation frame. Dragging the
  // timeline fires many input events; only the latest state is rasterized.
  $effect(() => {
    void activeHour;
    void layer;
    void windMode;
    void rainMode;
    void stormMode;
    void raudalMode;
    void domain;
    void data;
    void nowcast;
    void showFullField;
    void layersReady;
    scheduleUpdateMapFrame();
  });

  // Layer visibility, pilot kernel and citizen reports are independent of the
  // selected hour; keeping them out of the scrub path avoids running the
  // street kernel and rebuilding GeoJSON on every slider step.
  $effect(() => {
    void layer;
    void raudalMode;
    void liveSnapshot;
    void reports;
    void reportsVisible;
    void raudalPointsVisible;
    void layersReady;
    void nowcast;
    void raudalNowcast;
    const raudalVisible = layer === "flash_flood" ? "visible" : "none";
    for (const id of ["raudals-circle"]) {
      if (map?.getLayer(id)) map.setLayoutProperty(id, "visibility", raudalVisible);
    }
    if (map?.getLayer("citizen-reports-circle")) {
      map.setLayoutProperty("citizen-reports-circle", "visibility", reportsVisible ? "visible" : "none");
    }
    if (map?.getLayer("stations-circle")) {
      map.setLayoutProperty("stations-circle", "visibility", stationsVisible ? "visible" : "none");
    }
    const riskLineVisible = layer === "flash_flood" && raudalMode === "risk" ? "visible" : "none";
    if (map?.getLayer("raudal-pilot-line")) {
      map.setLayoutProperty("raudal-pilot-line", "visibility", riskLineVisible);
    }
    const depthLineVisible = layer === "flash_flood" && raudalMode === "depth" ? "visible" : "none";
    if (map?.getLayer("raudal-pilot-depth")) {
      map.setLayoutProperty("raudal-pilot-depth", "visibility", depthLineVisible);
    }
    const pointsVisible = layer === "flash_flood" && raudalPointsVisible ? "visible" : "none";
    for (const id of ["raudal-sen-circle", "raudal-facilities-circle"]) {
      if (map?.getLayer(id)) map.setLayoutProperty(id, "visibility", pointsVisible);
    }
    if (layer === "flash_flood") refreshPilotDynamic();
    refreshCitizenReports();
    // Station ETA vectors belong to the hourly hazard view; hide them so the
    // minute probability field is not confused with an ETA forecast.
    const etaVisible = nowcast?.grid ? "none" : "visible";
    for (const id of ["eta-vectors-line", "eta-vectors-label"]) {
      if (map?.getLayer(id)) map.setLayoutProperty(id, "visibility", etaVisible);
    }
  });

  // Trail updates are independent from the heavier street kernel and raster.
  $effect(() => {
    void layer;
    void layersReady;
    void raudalTrail;
    const trailVisible = layer === "flash_flood" ? "visible" : "none";
    for (const id of ["raudal-trail-halo", "raudal-trail-dot"]) {
      if (map?.getLayer(id)) map.setLayoutProperty(id, "visibility", trailVisible);
    }
    refreshRaudalTrail();
  });

  $effect(() => {
    void mapReady;
    void layersReady;
    void satIrAvailable;
    void satIrVersion;
    void satFrameUrl;
    void satGlmAvailable;
    void satIsLatest;
    void satOpacity;
    void glmMeta;
    void satVisible;
    void goesMotion;
    if (mapReady && layersReady) {
      addGoesLayers();
      refreshGoesMotionCone();
    }
  });

  function refreshGoesMotionCone() {
    if (!map || !map.isStyleLoaded()) return;
    const speed = Number(goesMotion?.speed_kmh);
    const uKmh = Number(goesMotion?.u_kmh);
    const vKmh = Number(goesMotion?.v_kmh);
    const hasMotion =
      satVisible &&
      Number.isFinite(speed) &&
      speed >= 5 &&
      Number.isFinite(uKmh) &&
      Number.isFinite(vKmh);

    let features = [];
    if (hasMotion) {
      const originLon = Number(pickedPoint?.lon ?? -57.6);
      const originLat = Number(pickedPoint?.lat ?? -25.28);
      const cosLat = Math.cos((originLat * Math.PI) / 180);
      const dLon = uKmh / (111.32 * cosLat);
      const dLat = vKmh / 111.32;
      const angle = Math.atan2(dLat, dLon);
      const dist = Math.hypot(dLon, dLat);
      const spread = (18 * Math.PI) / 180;
      const tipLon = originLon + dLon;
      const tipLat = originLat + dLat;
      const leftLon = originLon + dist * Math.cos(angle + spread);
      const leftLat = originLat + dist * Math.sin(angle + spread);
      const rightLon = originLon + dist * Math.cos(angle - spread);
      const rightLat = originLat + dist * Math.sin(angle - spread);
      features = [
        {
          type: "Feature",
          geometry: {
            type: "Polygon",
            coordinates: [[[originLon, originLat], [leftLon, leftLat], [tipLon, tipLat], [rightLon, rightLat], [originLon, originLat]]],
          },
          properties: { kind: "cone" },
        },
        {
          type: "Feature",
          geometry: {
            type: "LineString",
            coordinates: [[originLon, originLat], [tipLon, tipLat]],
          },
          properties: { kind: "axis" },
        },
        {
          type: "Feature",
          geometry: { type: "Point", coordinates: [tipLon, tipLat] },
          properties: { label: `ETA +60m · ${Math.round(speed)} km/h` },
        },
      ];
    }
    const fc = { type: "FeatureCollection", features };
    if (!map.getSource("goes-motion-cone")) {
      map.addSource("goes-motion-cone", { type: "geojson", data: fc });
      map.addLayer({
        id: "goes-motion-cone-fill",
        type: "fill",
        source: "goes-motion-cone",
        filter: ["==", "$type", "Polygon"],
        paint: { "fill-color": "#d97736", "fill-opacity": 0.16 },
      });
      map.addLayer({
        id: "goes-motion-cone-line",
        type: "line",
        source: "goes-motion-cone",
        filter: ["==", "$type", "LineString"],
        paint: { "line-color": "#d97736", "line-width": 2, "line-dasharray": [3, 2] },
      });
      map.addLayer({
        id: "goes-motion-eta-label",
        type: "symbol",
        source: "goes-motion-cone",
        filter: ["==", "$type", "Point"],
        layout: {
          "text-field": ["get", "label"],
          "text-size": 10.5,
          "text-font": ["Noto Sans Bold"],
          "text-offset": [0, -1.0],
        },
        paint: {
          "text-color": "#fde68a",
          "text-halo-color": "#0e1116",
          "text-halo-width": 1.5,
        },
      });
    } else {
      map.getSource("goes-motion-cone").setData(fc);
    }
  }

  $effect(() => {
    void stationsVisible;
    void layersReady;
    if (!map || !layersReady) return;
    if (map.getLayer("stations-circle")) {
      map.setLayoutProperty("stations-circle", "visibility", stationsVisible ? "visible" : "none");
      map.triggerRepaint();
    }
  });

  $effect(() => {
    void weathernextData;
    void aedesVisible;
    void hydroVisible;
    void layersReady;
    if (!map || !layersReady) return;
    const vis = aedesVisible ? "visible" : "none";
    for (const id of ["aedes-adm1-fill", "aedes-adm1-line"]) {
      if (map.getLayer(id)) map.setLayoutProperty(id, "visibility", vis);
    }
    // Dim storm raster when viewing extended climate/river layers so colors never collide.
    const rasterOp = aedesVisible || hydroVisible ? 0.14 : 0.82;
    for (const rid of ["hazard-raster-layer", "hazard-raster-macro-layer"]) {
      if (map.getLayer(rid)) map.setPaintProperty(rid, "raster-opacity", rasterOp);
    }
    refreshAedesLayer();
  });

  $effect(() => {
    void hydroData;
    void hydroVisible;
    void hydroDayOffset;
    void layersReady;
    if (!map || !layersReady) return;
    const vis = hydroVisible ? "visible" : "none";
    for (const id of ["hydro-corridor-line", "hydro-gauges-ring", "hydro-gauges-circle", "hydro-gauges-label"]) {
      if (map.getLayer(id)) map.setLayoutProperty(id, "visibility", vis);
    }
    refreshHydroLayer();
  });

  $effect(() => {
    void layersReady;
    syncPicked(pickedPoint);
  });

  $effect(() => {
    if (!view) return;
    if (view.tick === appliedViewTick) return;
    appliedViewTick = view.tick;
    if (!map || !mapReady) {
      pendingView = { ...view };
      return;
    }
    map.flyTo({ center: [view.lon, view.lat], zoom: view.zoom });
  });
</script>

<div
  id="map"
  bind:this={mapContainer}
  tabindex="-1"
  role="application"
  aria-label="Mapa interactivo de lluvia, tormenta, viento, granizo y raudal para Paraguay"
></div>
<canvas id="wind-canvas" bind:this={windCanvas}></canvas>
{#if emptyLayerNote && !aedesVisible && !hydroVisible}
  <div class="empty-layer-note" role="status">{emptyLayerNote}</div>
{/if}

<style>
  /* ScaleControl is created by MapLibre outside Svelte's scoped DOM. */
  :global(.maplibregl-ctrl-top-left) {
    margin-top: 52px;
  }
  :global(.maplibregl-ctrl-scale) {
    background: rgba(8, 15, 25, 0.72);
    border-color: rgba(148, 163, 184, 0.5);
    border-radius: 3px;
    color: #cbd5e1;
    font-size: 9px;
  }
  :global(.ara-dark-popup) {
    z-index: 30;
  }
  :global(.ara-dark-popup .maplibregl-popup-content) {
    background: #0f172a;
    color: #f8fafc;
    border: 1px solid #334155;
    border-radius: 10px;
    padding: 10px 12px;
    box-shadow: 0 10px 25px rgba(0, 0, 0, 0.6);
  }
  :global(.ara-dark-popup .maplibregl-popup-tip) {
    border-top-color: #0f172a;
    border-bottom-color: #0f172a;
  }
  :global(.ara-dark-popup .maplibregl-popup-close-button) {
    color: #94a3b8;
    font-size: 16px;
    padding: 2px 6px;
  }
  .empty-layer-note {
    position: fixed;
    left: 50%;
    top: 64px;
    transform: translateX(-50%);
    z-index: 16;
    padding: 6px 14px;
    border-radius: 999px;
    background: rgba(11, 15, 23, 0.88);
    border: 1px solid rgba(148, 163, 184, 0.35);
    color: #cbd5e1;
    font-size: 12px;
    font-weight: 600;
    pointer-events: none;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.45);
    backdrop-filter: blur(8px);
    white-space: nowrap;
  }
</style>

