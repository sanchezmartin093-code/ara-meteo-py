import test from "node:test";
import assert from "node:assert/strict";
import {
  buildRaudalTrail,
  normalizeReportsPayload,
  stationObservedMs,
  trailToFeatures,
} from "../src/lib/raudalTrail.js";

test("normalizeReportsPayload flattens GeoJSON features and flat arrays", () => {
  const geojson = {
    type: "FeatureCollection",
    features: [
      {
        type: "Feature",
        geometry: { type: "Point", coordinates: [-57.6, -25.3] },
        properties: {
          id: "r1",
          hazard: "raudal",
          timestamp_utc: "2026-12-19T01:00:00Z",
          severity: "severo",
        },
      },
    ],
  };
  const flat = normalizeReportsPayload(geojson);
  assert.equal(flat.length, 1);
  assert.equal(flat[0].approx_lon, -57.6);
  assert.equal(flat[0].approx_lat, -25.3);
  assert.equal(flat[0].hazard, "raudal");

  const arrayPayload = normalizeReportsPayload([
    { id: "r2", hazard: "raudal", approx_lon: -57.5, approx_lat: -25.2 },
  ]);
  assert.equal(arrayPayload.length, 1);
  assert.equal(arrayPayload[0].approx_lon, -57.5);
});

test("stationObservedMs parses DMH local offset and UTC timestamps", () => {
  const local = stationObservedMs({
    obs_local: "2026-12-18T19:50:00-0300",
  });
  assert.equal(local, Date.parse("2026-12-18T22:50:00Z"));
  assert.equal(
    stationObservedMs({ timestamp_utc: "2026-12-19T01:00:00Z" }),
    Date.parse("2026-12-19T01:00:00Z")
  );
  assert.equal(stationObservedMs({}), null);
});

test("buildRaudalTrail keeps 90-min station bursts and raudal reports, drops stale signals", () => {
  const now = Date.parse("2026-12-19T02:00:00Z");
  const stations = [
    {
      id: "86218",
      name: "Aeropuerto Silvio Pettirossi",
      severity: "storm",
      precip_mm: 22.8,
      rain_24h_mm: 30.8,
      lon: -57.514725,
      lat: -25.235822,
      source: "DMH_EMA",
      obs_local: "2026-12-18T21:30:00-0300", // 90 min before now
    },
    {
      id: "old",
      name: "Old station",
      severity: "storm",
      precip_mm: 30,
      lon: -57.5,
      lat: -25.2,
      obs_local: "2026-12-18T19:00:00-0300", // 240 min before now
    },
    {
      id: "light",
      name: "Light rain",
      severity: "rain",
      precip_mm: 1.2,
      lon: -57.6,
      lat: -25.3,
      obs_local: "2026-12-18T22:50:00-0300",
    },
  ];
  const reports = [
    {
      id: "rep1",
      hazard: "raudal",
      locality: "Luque",
      severity: "severo",
      water_depth_cm: 60,
      impassable: true,
      approx_lon: -57.49,
      approx_lat: -25.27,
      timestamp_utc: "2026-12-19T01:30:00Z",
    },
    {
      id: "rep2",
      hazard: "granizo",
      locality: "Asunción",
      approx_lon: -57.63,
      approx_lat: -25.28,
      timestamp_utc: "2026-12-19T01:45:00Z",
    },
    {
      id: "rep3",
      hazard: "raudal",
      locality: "Viejo",
      approx_lon: -57.63,
      approx_lat: -25.28,
      timestamp_utc: "2026-12-18T20:00:00Z",
    },
  ];
  const trail = buildRaudalTrail({ stations, reports, nowMs: now });
  assert.equal(trail.length, 2);
  const stationItem = trail.find((x) => x.kind === "station");
  const reportItem = trail.find((x) => x.kind === "report");
  assert.ok(stationItem);
  assert.equal(stationItem.age_min, 90);
  assert.match(stationItem.value_text, /22\.8 mm\/10 min/);
  assert.ok(reportItem);
  assert.equal(reportItem.age_min, 30);
  assert.match(reportItem.value_text, /60 cm/);
  assert.match(reportItem.value_text, /intransitable/);

  const features = trailToFeatures(trail);
  assert.equal(features.type, "FeatureCollection");
  assert.equal(features.features.length, 2);
  assert.ok(Array.isArray(features.features[0].geometry.coordinates));
});

test("buildRaudalTrail preserves previous signals when live station drops out", () => {
  const now = Date.parse("2026-12-19T02:00:00Z");
  const first = buildRaudalTrail({
    stations: [
      {
        id: "s1",
        name: "Luque",
        severity: "storm",
        precip_mm: 16,
        lon: -57.49,
        lat: -25.27,
        obs_local: "2026-12-18T21:30:00-0300",
      },
    ],
    nowMs: now - 20 * 60 * 1000,
  });
  const second = buildRaudalTrail({ stations: [], previous: first, nowMs: now });
  assert.equal(second.length, 1);
  assert.equal(second[0].age_min, 90);

  const later = buildRaudalTrail({
    stations: [],
    previous: first,
    nowMs: now + 60 * 60 * 1000,
  });
  assert.equal(later.length, 0);
});
