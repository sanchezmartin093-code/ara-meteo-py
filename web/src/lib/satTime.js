/**
 * Helpers for GOES-19 satellite frame chronology formatting (America/Asuncion & UTC).
 */

const TZ_PY = "America/Asuncion";

function formatClock(date, timeZone) {
  return new Intl.DateTimeFormat("es-PY", {
    timeZone,
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).format(date);
}

function pyDayKey(date) {
  return new Intl.DateTimeFormat("en-CA", {
    timeZone: TZ_PY,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(date);
}

function formatPyDayLabel(date, nowMs) {
  const targetKey = pyDayKey(date);
  const todayKey = pyDayKey(new Date(nowMs));
  if (targetKey === todayKey) return "Hoy";
  const yesterdayKey = pyDayKey(new Date(nowMs - 86_400_000));
  if (targetKey === yesterdayKey) return "Ayer";
  return new Intl.DateTimeFormat("es-PY", {
    timeZone: TZ_PY,
    day: "2-digit",
    month: "short",
  }).format(date);
}

export function formatRelativeAge(diffMs) {
  if (!Number.isFinite(diffMs) || diffMs < 0) return "En vivo";
  const mins = Math.round(diffMs / 60_000);
  if (mins <= 2) return "Hace instantes";
  if (mins < 60) return `Hace ${mins} min`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins > 0 ? `Hace ${hours} h ${remMins} min` : `Hace ${hours} h`;
}

function formatSpanLabel(spanMs) {
  if (!Number.isFinite(spanMs) || spanMs <= 0) return "en vivo";
  const mins = Math.round(spanMs / 60_000);
  if (mins < 60) return `${mins} min`;
  const hours = mins / 60;
  return Math.abs(hours - Math.round(hours)) < 0.15
    ? `${Math.round(hours)} h`
    : `${hours.toFixed(1).replace(".0", "")} h`;
}

/**
 * Computes human-readable chronological metadata for the active GOES-19 frame.
 */
export function formatSatFrameMeta(
  frames,
  frameIdx,
  fallbackVersion = "",
  nowMs = Date.now(),
  cadenceMin = 30
) {
  const cadence = Number.isFinite(Number(cadenceMin)) && Number(cadenceMin) > 0
    ? Math.round(Number(cadenceMin))
    : 30;
  const list = Array.isArray(frames) ? frames : [];
  const count = list.length;
  const idx = count > 0
    ? (frameIdx >= 0 && frameIdx < count ? frameIdx : count - 1)
    : 0;
  const active = count > 0 ? list[idx] : null;
  const rawTs = active?.timestamp_utc || fallbackVersion;

  const parseDate = (v) => {
    if (!v) return null;
    const d = new Date(v);
    return Number.isNaN(d.getTime()) ? null : d;
  };

  const activeDate = parseDate(rawTs);
  const firstDate = count > 0 ? parseDate(list[0]?.timestamp_utc) : null;
  const lastDate = count > 0 ? parseDate(list[count - 1]?.timestamp_utc) : null;
  const isLatest = count <= 1 || idx === count - 1;

  if (!activeDate) {
    return {
      valid: false,
      count,
      idx,
      isLatest,
      pyTime: "--:--",
      utcTime: "--:--",
      dayLabel: "Hoy",
      relativeLabel: `En vivo (~${cadence} min)`,
      indexLabel: count > 1 ? `${idx + 1}/${count}` : "1/1",
      progressPct: count > 1 ? Math.round((idx / (count - 1)) * 100) : 100,
      startLabel: "",
      endLabel: "",
      spanLabel: "en vivo",
      crossesMidnight: false,
    };
  }

  const pyTime = formatClock(activeDate, TZ_PY);
  const utcTime = formatClock(activeDate, "UTC");
  const dayLabel = formatPyDayLabel(activeDate, nowMs);
  const ageLabel = formatRelativeAge(nowMs - activeDate.getTime());
  const relativeLabel = isLatest && count > 1 ? `Última · ${ageLabel.toLowerCase()}` : ageLabel;

  const crossesMidnight = Boolean(firstDate && lastDate && pyDayKey(firstDate) !== pyDayKey(lastDate));
  const startLabel = firstDate
    ? `${crossesMidnight ? `${formatPyDayLabel(firstDate, nowMs)} ` : ""}${formatClock(firstDate, TZ_PY)}`
    : "";
  const endLabel = lastDate
    ? `${crossesMidnight ? `${formatPyDayLabel(lastDate, nowMs)} ` : ""}${formatClock(lastDate, TZ_PY)}`
    : "";
  const spanLabel = firstDate && lastDate && count > 1
    ? formatSpanLabel(lastDate.getTime() - firstDate.getTime())
    : "en vivo";

  return {
    valid: true,
    count,
    idx,
    isLatest,
    pyTime,
    utcTime,
    dayLabel,
    relativeLabel,
    indexLabel: count > 1 ? `${idx + 1}/${count}` : "1/1",
    progressPct: count > 1 ? Math.round((idx / (count - 1)) * 100) : 100,
    startLabel,
    endLabel,
    spanLabel,
    crossesMidnight,
  };
}
