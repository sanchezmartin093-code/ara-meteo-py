import test from "node:test";
import assert from "node:assert/strict";

import {
  applyPilotKernel,
  cnAdjusted,
  hazardIndexFromHv,
  interpolateRain,
  manningDepth,
  nrcsRunoffMm,
  streetHazard,
} from "../src/lib/raudalKernel.js";

test("NRCS runoff is bounded and increases with rain", () => {
  assert.equal(nrcsRunoffMm(0, 85), 0);
  assert.ok(nrcsRunoffMm(10, 85) >= 0);
  assert.ok(nrcsRunoffMm(100, 85) > nrcsRunoffMm(10, 85));
});

test("Manning depth is bounded and increases with flow", () => {
  const small = manningDepth(0.2, 8, 0.02);
  const large = manningDepth(3, 8, 0.02);
  assert.ok(small > 0);
  assert.ok(large > small);
  assert.ok(manningDepth(1e9, 8, 0.02) <= 2);
});

test("street hazard returns finite depth, velocity and h*v", () => {
  const result = streetHazard(
    { cn: 85, area_aportante_ha: 10, ancho_m: 8, pendiente_pct: 2 },
    50,
    60,
  );
  assert.ok(result.depth_m >= 0);
  assert.ok(result.velocity_ms >= 0);
  assert.ok(result.hv >= 0);
  assert.ok(Number.isFinite(result.hv));
});

test("h*v maps to a 0-100 screening index", () => {
  assert.equal(hazardIndexFromHv(0), 0);
  assert.equal(hazardIndexFromHv(0.5), 100);
  assert.equal(hazardIndexFromHv(1), 100);
});

test("IDW filters stale stations and interpolates API5", () => {
  const nowMs = Date.parse("2026-12-13T15:00:00Z");
  const fresh = {
    id: "A", lon: -57.60, lat: -25.28, precip_mm: 8, api5_mm: 20, api5_hours: 26,
    obs_local: "2026-12-13T14:55:00-0300",
  };
  const stale = {
    id: "B", lon: -57.61, lat: -25.28, precip_mm: 20, api5_mm: 60,
    obs_local: "2026-12-13T10:00:00-0300",
  };
  const result = interpolateRain([fresh, stale], -57.60, -25.28, { nowMs });
  assert.equal(result.stations_used, 1);
  assert.equal(result.stale_filtered, 1);
  assert.equal(result.rain_mm_h, 48);
  assert.equal(result.api5_mm, 20);
  assert.equal(result.api5_hours, 26);
});

test("API5 adjusts CN for dry and wet antecedent conditions", () => {
  assert.ok(cnAdjusted(85, 5) < 85);
  assert.ok(cnAdjusted(85, 40) > 85);
  assert.equal(cnAdjusted(85, 20), 85);
});

test("24 h rain is used as a labelled API5 fallback", () => {
  const features = [
    {
      type: "Feature",
      geometry: {
        type: "LineString",
        coordinates: [[-57.60, -25.28], [-57.59, -25.28]],
      },
      properties: { cn: 85, area_aportante_ha: 10, ancho_m: 8, pendiente_pct: 2 },
    },
  ];
  const out = applyPilotKernel(features, {
    stations: [{ id: "A", lon: -57.60, lat: -25.28, precip_mm: 2, rain_24h_mm: 30 }],
    nowcastAt: () => 0,
    nowMs: Date.parse("2026-12-13T15:00:00Z"),
  });
  assert.equal(out[0].properties.api5_status, "fallback_24h");
  assert.equal(out[0].properties.api5_mm, 30);
  assert.ok(out[0].properties.cn_ajustado > 85);
});

test("pilot kernel uses observed rain and nowcast", () => {
  const features = [
    {
      type: "Feature",
      geometry: {
        type: "LineString",
        coordinates: [[-57.60, -25.28], [-57.59, -25.28]],
      },
      properties: { cn: 85, area_aportante_ha: 10, ancho_m: 8, pendiente_pct: 2 },
    },
  ];
  const out = applyPilotKernel(features, {
    stations: [{ id: "A", lon: -57.60, lat: -25.28, precip_mm: 8 }],
    nowcastAt: () => 0.5,
    nowcastWeightMmH: 10,
  });
  assert.equal(out[0].properties.dynamic_source, "DMH IDW observed");
  assert.equal(out[0].properties.observed_rain_mm_h, 48);
  assert.ok(out[0].properties.dynamic_risk >= 0);
});

test("local susceptibility scales the street risk within a bounded factor", () => {
  const makeFeatures = () => [
    {
      type: "Feature",
      geometry: {
        type: "LineString",
        coordinates: [[-57.60, -25.28], [-57.59, -25.28]],
      },
      properties: { cn: 85, area_aportante_ha: 10, ancho_m: 8, pendiente_pct: 2 },
    },
  ];
  const baseOptions = {
    stations: [{ id: "A", lon: -57.60, lat: -25.28, precip_mm: 8 }],
    nowcastAt: () => 0,
  };
  const low = applyPilotKernel(makeFeatures(), {
    ...baseOptions,
    susceptibilityAt: () => 0.25,
  })[0].properties;
  const high = applyPilotKernel(makeFeatures(), {
    ...baseOptions,
    susceptibilityAt: () => 0.85,
  })[0].properties;
  assert.equal(low.susceptibility, 0.25);
  assert.equal(high.susceptibility, 0.85);
  assert.ok(high.dynamic_risk > low.dynamic_risk, `${high.dynamic_risk} > ${low.dynamic_risk}`);
  assert.ok(high.dynamic_risk <= 100 && low.dynamic_risk >= 0);
  // Missing local value keeps the original 1.0 factor (backward compatible).
  const none = applyPilotKernel(makeFeatures(), baseOptions)[0].properties;
  assert.equal(none.susceptibility, null);
  assert.equal(none.susceptibility_factor, 1);
});
