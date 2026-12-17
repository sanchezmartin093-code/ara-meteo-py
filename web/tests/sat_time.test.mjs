import test from "node:test";
import assert from "node:assert/strict";
import { formatRelativeAge, formatSatFrameMeta } from "../src/lib/satTime.js";

test("formatRelativeAge formats minutes and hours clearly", () => {
  assert.equal(formatRelativeAge(60_000), "Hace instantes");
  assert.equal(formatRelativeAge(20 * 60_000), "Hace 20 min");
  assert.equal(formatRelativeAge(90 * 60_000), "Hace 1 h 30 min");
  assert.equal(formatRelativeAge(120 * 60_000), "Hace 2 h");
});

test("formatSatFrameMeta handles midnight crossing and latest vs historical frames", () => {
  // 2026-12-17T10:50:00Z = 07:50 PY (UTC-3)
  const nowMs = Date.parse("2026-12-17T10:50:00Z");
  const frames = [
    { timestamp_utc: "2026-12-17T01:00:00Z" }, // 22:00 PY (Ayer)
    { timestamp_utc: "2026-12-17T06:00:00Z" }, // 03:00 PY (Hoy)
    { timestamp_utc: "2026-12-17T10:40:00Z" }, // 07:40 PY (Hoy)
  ];

  const first = formatSatFrameMeta(frames, 0, "", nowMs);
  assert.equal(first.valid, true);
  assert.equal(first.isLatest, false);
  assert.equal(first.dayLabel, "Ayer");
  assert.equal(first.pyTime, "22:00");
  assert.equal(first.utcTime, "01:00");
  assert.equal(first.indexLabel, "1/3");
  assert.equal(first.progressPct, 0);
  assert.equal(first.crossesMidnight, true);
  assert.equal(first.startLabel, "Ayer 22:00");
  assert.equal(first.endLabel, "Hoy 07:40");

  const latest = formatSatFrameMeta(frames, 2, "", nowMs);
  assert.equal(latest.isLatest, true);
  assert.equal(latest.dayLabel, "Hoy");
  assert.equal(latest.pyTime, "07:40");
  assert.equal(latest.relativeLabel, "Última · hace 10 min");
  assert.equal(latest.progressPct, 100);
});

test("formatSatFrameMeta handles missing/invalid timestamps gracefully", () => {
  const empty = formatSatFrameMeta([], -1, "");
  assert.equal(empty.valid, false);
  assert.equal(empty.pyTime, "--:--");
  assert.equal(empty.isLatest, true);
  assert.equal(empty.relativeLabel, "En vivo (~30 min)");
  const tenMin = formatSatFrameMeta([], -1, "", Date.now(), 10);
  assert.equal(tenMin.relativeLabel, "En vivo (~10 min)");
});
