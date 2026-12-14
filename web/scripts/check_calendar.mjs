#!/usr/bin/env node
/**
 * Verifies that forecast calendar dates in America/Asuncion align with the
 * current clock and never display expired live cycles silently.
 *
 * Usage:
 *   node scripts/check_calendar.mjs
 *   node scripts/check_calendar.mjs --file public/data/mvp_hourly.json
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  effectiveForecastBaseUtc,
  formatAsuncionCalendarDay,
  formatAsuncionTime,
  isForecastExpired,
} from "../src/lib/geo.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const fileIdx = args.indexOf("--file");
const targetFile =
  fileIdx >= 0 && args[fileIdx + 1]
    ? path.resolve(process.cwd(), args[fileIdx + 1])
    : path.resolve(__dirname, "../public/data/mvp_hourly.json");

const raw = fs.readFileSync(targetFile, "utf8");
const payload = JSON.parse(raw);
const meta = payload?.meta ?? {};
const hours = Array.isArray(meta.forecast_hours) ? meta.forecast_hours : [0, 1, 2, 3, 6, 12, 18, 24];
const nowMs = Date.now();

const baseUtc = effectiveForecastBaseUtc(meta, nowMs);
const expired = isForecastExpired(meta, hours, nowMs);

console.log(`Archivo: ${path.relative(process.cwd(), targetFile)}`);
console.log(`Modo: ${meta.data_mode || "desconocido"} | generated_utc: ${meta.generated_utc || "N/D"}`);
console.log(`Base efectiva calendario: ${baseUtc}`);
console.log("Pasos en America/Asuncion:");
for (const h of hours) {
  console.log(`  +${String(h).padStart(2, " ")}h -> ${formatAsuncionCalendarDay(baseUtc, h, nowMs)} · ${formatAsuncionTime(baseUtc, h)} PY`);
}

if (expired) {
  console.error("ERROR: El ciclo en vivo está vencido (todos los pasos están en el pasado). Ejecutá la ingesta (make nwp / clima-ingest --once).");
  process.exit(1);
}

console.log("OK: Calendario alineado con la fecha actual en America/Asuncion.");
