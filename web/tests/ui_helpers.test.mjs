import test from "node:test";
import assert from "node:assert/strict";
import { readViewState } from "../src/lib/urlState.js";
import {
  asuncionDateKey,
  compassDirection,
  effectiveForecastBaseUtc,
  formatAsuncionCalendarDay,
  haversineKm,
  isForecastExpired,
  nearbyReports,
  nearestStation,
  decodeFrameBinary,
  hazardIndex,
  renderGridToCanvas,
  extractContours,
  severityArray,
  LAYER_META,
} from "../src/lib/geo.js";

function installMemoryStorage() {
  const store = new Map();
  globalThis.localStorage = {
    getItem(k) {
      return store.has(k) ? store.get(k) : null;
    },
    setItem(k, v) {
      store.set(k, String(v));
    },
    removeItem(k) {
      store.delete(k);
    },
    clear() {
      store.clear();
    },
  };
  return store;
}

test("readViewState parses valid layer, mode, h, domain and dept", () => {
  const view = readViewState("?layer=rain&mode=prob&h=6&domain=focus_py&dept=cen");
  assert.deepEqual(view, {
    layer: "rain",
    mode: "prob",
    h: 6,
    domain: "focus_py",
    dept: "CEN",
  });
});

test("readViewState rejects invalid dept and out-of-range h", () => {
  const view = readViewState("?layer=unknown&h=999&dept=invalid_123");
  assert.deepEqual(view, {
    layer: null,
    mode: null,
    h: null,
    domain: null,
    dept: null,
  });
});

test("savedPlaces stores at most 3 places, migrates legacy dept and resolves nearestDepartment", async () => {
  installMemoryStorage();
  const {
    listPlaces,
    savePlace,
    removePlace,
    activePlace,
    migrateLegacyPlaces,
    nearestDepartment,
  } = await import("../src/lib/savedPlaces.js");

  localStorage.setItem("ara_pinned_dept", "ASU");
  const migrated = migrateLegacyPlaces();
  assert.equal(migrated.length, 1);
  assert.equal(migrated[0].deptId, "ASU");

  savePlace({ id: "p1", label: "Casa", deptId: "CEN" });
  savePlace({ id: "p2", label: "Trabajo", deptId: "ASU" });
  savePlace({ id: "p3", label: "Encarnación", deptId: "ITA" });
  const capped = savePlace({ id: "p4", label: "CDE", deptId: "AA" });

  assert.equal(capped.length, 3);
  assert.equal(activePlace()?.label, "CDE");

  removePlace("p4");
  assert.equal(listPlaces().length, 2);

  const nearAsu = nearestDepartment(-57.63, -25.28);
  assert.equal(nearAsu.id, "ASU");
});

test("geo helpers compute haversineKm, nearestStation, nearbyReports and compassDirection", () => {
  const distAsuToLuque = haversineKm(-57.635, -25.282, -57.49, -25.266);
  assert.ok(distAsuToLuque > 12 && distAsuToLuque < 18);

  const stations = [
    { id: "SGAS", name: "Silvio Pettirossi", lat: -25.24, lon: -57.52 },
    { id: "SGEN", name: "Encarnación", lat: -27.33, lon: -55.86 },
  ];
  const nearest = nearestStation(stations, -57.63, -25.28, 80);
  assert.equal(nearest?.station.id, "SGAS");
  assert.ok(nearest.distKm < 15);

  const tooFar = nearestStation(stations, -60.0, -21.0, 80);
  assert.equal(tooFar, null);

  const reports = [
    { id: "r1", hazard: "raudal", approx_lat: -25.29, approx_lon: -57.60, impassable: true },
    { id: "r2", hazard: "granizo", approx_lat: -26.5, approx_lon: -56.0, impassable: false },
  ];
  const near = nearbyReports(reports, -57.63, -25.28, 15);
  assert.equal(near.length, 1);
  assert.equal(near[0].report.id, "r1");

  assert.equal(compassDirection(0), "N");
  assert.equal(compassDirection(45), "NE");
  assert.equal(compassDirection(225), "SO");
  assert.equal(compassDirection(270), "O");
  assert.equal(compassDirection(NaN), null);
});

test("calendar helpers handle America/Asuncion midnight, demo_fallback anchoring and expired live cycles", () => {
  // 2026-12-14T14:30:00Z = 2026-12-14 11:30 PY
  const nowMs = Date.parse("2026-12-14T14:30:00Z");

  // 2026-12-14T02:00:00Z is 2026-12-13 23:00 PY (Ayer)
  assert.equal(asuncionDateKey(new Date("2026-12-14T02:00:00Z")), "2026-12-13");
  // 2026-12-14T03:00:00Z is 2026-12-14 00:00 PY (Hoy)
  assert.equal(asuncionDateKey(new Date("2026-12-14T03:00:00Z")), "2026-12-14");

  // Demo fallback with an old generated_utc must anchor to current hour ("Hoy")
  const demoBase = effectiveForecastBaseUtc(
    { data_mode: "demo_fallback", generated_utc: "2026-12-10T00:00:00Z" },
    nowMs,
  );
  assert.equal(demoBase, "2026-12-14T14:00:00.000Z");
  assert.match(formatAsuncionCalendarDay(demoBase, 0, nowMs), /^Hoy /);
  assert.match(formatAsuncionCalendarDay(demoBase, 24, nowMs), /^Mañana /);
  assert.equal(
    isForecastExpired({ data_mode: "demo_fallback", generated_utc: "2026-12-10T00:00:00Z" }, [0, 24], nowMs),
    false,
  );

  // Live cycle from 2026-12-13T00:00:00Z with max +24h ends at 2026-12-14T00:00:00Z (< nowMs)
  assert.equal(
    isForecastExpired({ data_mode: "live_gfs", generated_utc: "2026-12-13T00:00:00Z" }, [0, 24], nowMs),
    true,
  );
  // Fresh live cycle from 2026-12-14T12:00:00Z is not expired
  assert.equal(
    isForecastExpired({ data_mode: "live_gfs", generated_utc: "2026-12-14T12:00:00Z" }, [0, 24], nowMs),
    false,
  );
});


test("decodeFrameBinary reads compact ARAF frame layout and rejects bad magic", () => {
  const nx = 2;
  const ny = 2;
  const cells = nx * ny;
  const buf = new ArrayBuffer(10 + cells * 18);
  const bytes = new Uint8Array(buf);
  const view = new DataView(buf);
  bytes.set([0x41, 0x52, 0x41, 0x46]); // ARAF
  bytes[4] = 1;
  view.setUint16(5, nx, true);
  view.setUint16(7, ny, true);
  bytes[9] = 0;
  let off = 10;
  // 7 hazard arrays: rain, storm, wind_gust, hail_proxy, flash_flood, rain_any, rain_torrential
  for (let k = 0; k < 7; k += 1) {
    bytes.set([k * 10 + 1, k * 10 + 2, k * 10 + 3, k * 10 + 4], off);
    off += cells;
  }
  const scales = [100, 10, 10, 10, 1];
  for (let k = 0; k < 5; k += 1) {
    for (let i = 0; i < cells; i += 1) {
      view.setUint16(off + i * 2, 10 * scales[k], true);
    }
    off += cells * 2;
  }
  bytes.set([0, 1, 0, 1], off);
  const frame = decodeFrameBinary(buf, { nx, ny });
  assert.ok(frame);
  assert.equal(frame.rain[0], 1);
  assert.equal(frame.rain_torrential[0], 61);
  assert.equal(frame.rain_mmh[0], 10);
  assert.equal(frame.gust_kmh[0], 10);
  assert.equal(frame.cape_jkg[0], 10);
  assert.deepEqual(Array.from(frame.sallj_flag), [0, 1, 0, 1]);

  const bad = new Uint8Array(buf);
  bad[0] = 0;
  assert.equal(decodeFrameBinary(bad, { nx, ny }), null);
  assert.match(LAYER_META.rain.full, /≥15 mm\/h/);
});

test("compact frames decode to typed arrays and render through the fast path", () => {
  const nx = 3;
  const ny = 2;
  const cells = nx * ny;
  const buf = new ArrayBuffer(10 + cells * 18);
  const bytes = new Uint8Array(buf);
  const view = new DataView(buf);
  bytes.set([0x41, 0x52, 0x41, 0x46]);
  bytes[4] = 1;
  view.setUint16(5, nx, true);
  view.setUint16(7, ny, true);
  let off = 10;
  // rain values 40, storm values 80, other hazards zero
  bytes.set([40, 40, 40, 40, 40, 40], off); off += cells;
  bytes.set([80, 0, 80, 0, 80, 0], off); off += cells;
  for (let k = 0; k < 5; k += 1) { bytes.fill(0, off, off + cells); off += cells; }
  for (let k = 0; k < 5; k += 1) {
    for (let i = 0; i < cells; i += 1) {
      view.setUint16(off + i * 2, 10 * [100, 10, 10, 10, 1][k], true);
    }
    off += cells * 2;
  }
  const grid = { bbox: [-60, -25, -55, -20], nx, ny };
  const frame = decodeFrameBinary(buf, grid);
  assert.ok(frame.rain instanceof Uint8Array);
  assert.ok(frame.rain_mmh instanceof Float32Array);
  const hazard = hazardIndex(frame, grid);
  assert.deepEqual(Array.from(hazard), [80, 40, 80, 40, 80, 40]);
  const sev = severityArray(frame.rain_mmh, [2, 10, 25, 50]);
  assert.deepEqual(Array.from(sev), [65, 65, 65, 65, 65, 65]);
  const canvas = {
    width: 0,
    height: 0,
    getContext() {
      return {
        createImageData(w, h) {
          return { data: new Uint8ClampedArray(w * h * 4), width: w, height: h };
        },
        putImageData() {},
      };
    },
  };
  assert.equal(
    renderGridToCanvas(canvas, hazard, grid, { fullField: true, mode: "hazard", layer: "threat" }),
    true
  );
  assert.equal(canvas.width, nx * 2);
  assert.equal(canvas.height, ny * 2);
  const contours = extractContours(hazard, grid, [{ thr: 60 }]);
  assert.ok(contours.lines.features.length > 0);
});
