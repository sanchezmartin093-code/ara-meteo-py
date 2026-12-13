import test from "node:test";
import assert from "node:assert/strict";

import {
  applyPilotKernel,
  hazardIndexFromHv,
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
  assert.equal(out[0].properties.dynamic_source, "DMH observed");
  assert.equal(out[0].properties.observed_rain_mm_h, 48);
  assert.ok(out[0].properties.dynamic_risk >= 0);
});
