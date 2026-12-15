#!/usr/bin/env python3
"""External source-freshness monitor for Ara Alert.

Read-only GET probes against the local API. The monitor checks service health,
GFS/GEFS report age, GOES product/numeric freshness, ECMWF cycle freshness and
the wake-low detector status. It never authenticates, never sends tokens and
never reads personal data.

Usage:
    python3 scripts/monitor_sources.py
    python3 scripts/monitor_sources.py --base-url http://127.0.0.1:8766 --timeout 10
    python3 scripts/monitor_sources.py --json
    python3 scripts/monitor_sources.py --strict
    python3 scripts/monitor_sources.py --dry-run
    python3 scripts/monitor_sources.py --selftest

Exit codes:
    0  healthy
    1  critical failure, or any warning/degradation with --strict
    2  degraded/warning without --strict (also argparse usage errors)
    3  unexpected internal monitor error
"""

from __future__ import annotations

import argparse
import json
import math
import sys
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from typing import Any

UA = "AraAlert-SourceMonitor/1.0 (+https://www.ara-alert.com/)"
DEFAULT_BASE_URL = "http://127.0.0.1:8766"
DEFAULT_TIMEOUT = 10.0
MAX_BYTES = 16 * 1024 * 1024

REQUIRED_ENDPOINTS: tuple[tuple[str, str], ...] = (
    ("health", "/health"),
    ("sources", "/api/sources"),
    ("goes_products", "/api/goes/products.json"),
    ("goes_numeric", "/api/goes/numeric.json"),
    ("goes_motion", "/api/goes/motion.json"),
    ("shadow_status", "/api/nowcast/shadow-status"),
    ("ecmwf", "/api/nwp/ecmwf.json"),
)
STATIONS_ENDPOINT = "/api/stations/live"
HEALTH_FALLBACK_ENDPOINT = "/api/health"

DEFAULT_THRESHOLDS: dict[str, float] = {
    "nwp_gfs_max_age_hours": 8.0,
    "nwp_gefs_max_age_hours": 8.0,
    "goes_max_age_minutes": 40.0,
    "goes_motion_max_age_minutes": 40.0,
    "archive_max_age_minutes": 40.0,
    "archive_min_recent_coverage": 0.85,
    "ecmwf_max_age_hours": 24.0,
}

FUTURE_TOLERANCE_SECONDS = 300.0


@dataclass
class FetchResult:
    ok: bool
    status: int | None
    payload: Any
    error: str


def iso_utc(value: datetime) -> str:
    return value.astimezone(timezone.utc).isoformat().replace("+00:00", "Z")


def parse_timestamp(value: Any) -> datetime:
    if not isinstance(value, str) or not value.strip():
        raise ValueError("missing timestamp")
    text = value.strip()
    if text.endswith(("Z", "z")):
        text = text[:-1] + "+00:00"
    parsed = datetime.fromisoformat(text)
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=timezone.utc)
    return parsed.astimezone(timezone.utc)


def validate_base_url(value: str) -> str:
    base = value.strip().rstrip("/")
    parts = urllib.parse.urlsplit(base)
    if parts.scheme not in {"http", "https"}:
        raise ValueError("base URL must start with http:// or https://")
    if not parts.netloc:
        raise ValueError("base URL must include a host")
    if parts.username is not None or parts.password is not None:
        raise ValueError("base URL must not contain credentials")
    if parts.query or parts.fragment:
        raise ValueError("base URL must not contain a query string or fragment")
    return base


def fetch_json(base_url: str, path: str, timeout: float) -> FetchResult:
    """Fetch one JSON document with GET. No auth headers or cookies."""
    request = urllib.request.Request(
        base_url + path,
        headers={"Accept": "application/json", "User-Agent": UA},
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            status = response.status
            raw = response.read(MAX_BYTES + 1)
    except urllib.error.HTTPError as exc:
        return FetchResult(False, exc.code, None, f"HTTP {exc.code}")
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        reason = getattr(exc, "reason", exc)
        return FetchResult(False, None, None, f"{type(exc).__name__}: {reason}")

    if status < 200 or status >= 300:
        return FetchResult(False, status, None, f"HTTP {status}")
    if len(raw) > MAX_BYTES:
        return FetchResult(False, status, None, f"response larger than {MAX_BYTES} bytes")
    try:
        payload = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        return FetchResult(False, status, None, f"invalid JSON: {exc}")
    return FetchResult(True, status, payload, "")


def finding(
    check: str,
    level: str,
    state: str,
    detail: str,
    endpoint: str,
    *,
    timestamp: str | None = None,
    age_seconds: float | None = None,
    max_age_seconds: float | None = None,
) -> dict[str, Any]:
    item: dict[str, Any] = {
        "check": check,
        "level": level,
        "state": state,
        "endpoint": endpoint,
        "detail": detail,
    }
    if timestamp is not None:
        item["timestamp_utc"] = timestamp
    if age_seconds is not None:
        item["age_minutes"] = round(age_seconds / 60.0, 1)
    if max_age_seconds is not None:
        item["max_age_minutes"] = round(max_age_seconds / 60.0, 1)
    return item


def freshness(
    check: str,
    endpoint: str,
    raw_value: Any,
    max_age_seconds: float,
    now: datetime,
    label: str,
) -> dict[str, Any]:
    """Assess one timestamp. Missing values are unknown, never assumed stale."""
    if raw_value is None or (isinstance(raw_value, str) and not raw_value.strip()):
        return finding(
            check,
            "warning",
            "unknown",
            f"{label}: timestamp missing; freshness not assessed",
            endpoint,
            max_age_seconds=max_age_seconds,
        )
    try:
        timestamp = parse_timestamp(raw_value)
    except ValueError:
        return finding(
            check,
            "critical",
            "invalid",
            f"{label}: invalid timestamp {raw_value!r}",
            endpoint,
            max_age_seconds=max_age_seconds,
        )

    age_seconds = (now - timestamp).total_seconds()
    if age_seconds < -FUTURE_TOLERANCE_SECONDS:
        return finding(
            check,
            "warning",
            "unknown",
            f"{label}: timestamp {iso_utc(timestamp)} is "
            f"{-age_seconds / 60.0:.1f} min in the future (clock skew?)",
            endpoint,
            timestamp=iso_utc(timestamp),
            max_age_seconds=max_age_seconds,
        )
    age_seconds = max(0.0, age_seconds)
    max_minutes = max_age_seconds / 60.0
    if age_seconds > max_age_seconds:
        return finding(
            check,
            "warning",
            "stale",
            f"{label}: age {age_seconds / 60.0:.1f} min > {max_minutes:.1f} min",
            endpoint,
            timestamp=iso_utc(timestamp),
            age_seconds=age_seconds,
            max_age_seconds=max_age_seconds,
        )
    return finding(
        check,
        "ok",
        "ok",
        f"{label}: age {age_seconds / 60.0:.1f} min <= {max_minutes:.1f} min",
        endpoint,
        timestamp=iso_utc(timestamp),
        age_seconds=age_seconds,
        max_age_seconds=max_age_seconds,
    )


def health_checks(response: FetchResult, endpoint: str) -> tuple[list[dict[str, Any]], bool]:
    """Return health findings and whether /health exposed wake_low_status."""
    if not response.ok:
        return [finding("health.fetch", "critical", "error",
                        f"health probe failed: {response.error}", endpoint)], False
    payload = response.payload
    if not isinstance(payload, dict):
        return [finding("health.schema", "critical", "invalid",
                        "health payload is not a JSON object", endpoint)], False

    checks: list[dict[str, Any]] = []
    status = payload.get("status")
    if not isinstance(status, str) or not status:
        checks.append(finding("health.status", "critical", "invalid",
                              "health.status missing or not a string", endpoint))
    elif status == "ok":
        checks.append(finding("health.status", "ok", "ok", "status=ok", endpoint))
    else:
        checks.append(finding("health.status", "critical", "degraded",
                              f"status={status}", endpoint))

    kill_switch = payload.get("kill_switch")
    if kill_switch is True:
        checks.append(finding("health.kill_switch", "critical", "degraded",
                              "kill_switch=true (service intentionally stopped)", endpoint))
    elif kill_switch is False:
        checks.append(finding("health.kill_switch", "ok", "ok", "kill_switch=false", endpoint))
    else:
        checks.append(finding("health.kill_switch", "warning", "unknown",
                              "kill_switch flag missing or not boolean; not assumed false",
                              endpoint))

    exposed = "wake_low_status" in payload
    return checks, exposed


def artifact_status(
    check: str,
    endpoint: str,
    payload: dict[str, Any],
    label: str,
    *,
    good: set[str],
    partial: set[str],
    missing: set[str],
) -> dict[str, Any]:
    status = payload.get("status")
    if not isinstance(status, str) or not status:
        return finding(check, "critical", "invalid",
                       f"{label}: status missing or not a string", endpoint)
    if status in good:
        return finding(check, "ok", "ok", f"{label}: status={status}", endpoint)
    if status in partial:
        return finding(check, "warning", "partial",
                       f"{label}: status={status}", endpoint)
    if status in missing:
        return finding(check, "warning", "missing",
                       f"{label}: status={status} (artifact absent or unusable)", endpoint)
    return finding(check, "warning", "unknown",
                   f"{label}: status={status} (unrecognised)", endpoint)


def source_checks(
    response: FetchResult,
    now: datetime,
    thresholds: dict[str, float],
    endpoint: str,
) -> list[dict[str, Any]]:
    if not response.ok:
        return [finding("sources.fetch", "critical", "error",
                        f"source list probe failed: {response.error}", endpoint)]
    payload = response.payload
    if not isinstance(payload, list):
        return [finding("sources.schema", "critical", "invalid",
                        "source list is not a JSON array", endpoint)]

    by_id: dict[str, dict[str, Any]] = {}
    for item in payload:
        if isinstance(item, dict) and isinstance(item.get("id"), str):
            by_id[item["id"]] = item

    checks: list[dict[str, Any]] = []
    for source_id, key, label, threshold_key in (
        ("nwp_gfs", "gfs", "GFS 0.25°", "nwp_gfs_max_age_hours"),
        ("nwp_gefs", "gefs", "GEFS 0.25°", "nwp_gefs_max_age_hours"),
    ):
        item = by_id.get(source_id)
        prefix = f"sources.{key}"
        if item is None:
            checks.append(finding(
                f"{prefix}.freshness", "warning", "unknown",
                f"{label}: source id {source_id!r} not reported by /api/sources; "
                "freshness not assessed",
                endpoint,
            ))
            continue

        status = item.get("status")
        if status == "live":
            checks.append(finding(f"{prefix}.status", "ok", "ok",
                                  f"{label}: status=live", endpoint))
        elif status == "degraded":
            checks.append(finding(f"{prefix}.status", "warning", "degraded",
                                  f"{label}: status=degraded", endpoint))
        elif status == "stale":
            checks.append(finding(f"{prefix}.status", "warning", "stale",
                                  f"{label}: status=stale", endpoint))
        elif status == "frozen_case":
            checks.append(finding(f"{prefix}.status", "warning", "frozen",
                                  f"{label}: status=frozen_case (frozen/demo data, not live)",
                                  endpoint))
        elif status == "pending":
            checks.append(finding(f"{prefix}.status", "warning", "unknown",
                                  f"{label}: status=pending (no successful cycle yet)",
                                  endpoint))
        elif isinstance(status, str) and status:
            checks.append(finding(f"{prefix}.status", "warning", "unknown",
                                  f"{label}: status={status} (unrecognised)", endpoint))
        else:
            checks.append(finding(f"{prefix}.status", "warning", "unknown",
                                  f"{label}: status missing; not assumed live", endpoint))

        checks.append(freshness(
            f"{prefix}.freshness",
            endpoint,
            item.get("last_ok_utc"),
            thresholds[threshold_key] * 3600.0,
            now,
            f"{label} last_ok_utc",
        ))
    return checks


def goes_checks(
    response: FetchResult,
    now: datetime,
    max_age_minutes: float,
    endpoint: str,
    name: str,
    label: str,
) -> list[dict[str, Any]]:
    if not response.ok:
        return [finding(f"{name}.fetch", "critical", "error",
                        f"{label} probe failed: {response.error}", endpoint)]
    payload = response.payload
    if not isinstance(payload, dict):
        return [finding(f"{name}.schema", "critical", "invalid",
                        f"{label} payload is not a JSON object", endpoint)]

    checks = [artifact_status(
        f"{name}.status",
        endpoint,
        payload,
        label,
        good={"ok"},
        partial={"partial"},
        missing={"pending", "unavailable"},
    )]
    status = payload.get("status")
    if status not in {"pending", "unavailable"}:
        checks.append(freshness(
            f"{name}.freshness",
            endpoint,
            payload.get("frame_utc"),
            max_age_minutes * 60.0,
            now,
            f"{label} frame_utc",
        ))
    return checks


def goes_motion_checks(
    response: FetchResult,
    now: datetime,
    max_age_minutes: float,
    endpoint: str,
) -> list[dict[str, Any]]:
    """Monitor the satellite optical-flow artifact used by the 0-60 min nowcast."""
    if not response.ok:
        return [finding("goes_motion.fetch", "critical", "error",
                        f"GOES motion probe failed: {response.error}", endpoint)]
    payload = response.payload
    if not isinstance(payload, dict):
        return [finding("goes_motion.schema", "critical", "invalid",
                        "GOES motion payload is not a JSON object", endpoint)]

    checks: list[dict[str, Any]] = []
    status = payload.get("status")
    if status in {"research-not-integrated", "ok"}:
        checks.append(finding("goes_motion.status", "ok", "ok",
                              f"GOES motion: status={status}", endpoint))
    elif status in {"pending", "unavailable", "missing"}:
        checks.append(finding("goes_motion.status", "critical", "missing",
                              f"GOES motion: status={status} (scheduled job missing/failed)",
                              endpoint))
    elif isinstance(status, str) and status:
        checks.append(finding("goes_motion.status", "warning", "unknown",
                              f"GOES motion: status={status} (unrecognised)", endpoint))
    else:
        checks.append(finding("goes_motion.status", "critical", "invalid",
                              "GOES motion: status missing", endpoint))

    if status not in {"pending", "unavailable", "missing"}:
        fresh = freshness(
            "goes_motion.freshness",
            endpoint,
            payload.get("generated_utc"),
            max_age_minutes * 60.0,
            now,
            "GOES motion generated_utc",
        )
        if fresh.get("state") == "stale":
            fresh["level"] = "critical"
            fresh["detail"] += " (optical-flow scheduler stalled)"
        checks.append(fresh)

        score = payload.get("score")
        if isinstance(score, bool) or not isinstance(score, (int, float)) or not math.isfinite(score):
            checks.append(finding("goes_motion.score", "critical", "invalid",
                                  "GOES motion: score missing or non-finite", endpoint))
        elif score < 0.3:
            checks.append(finding("goes_motion.score", "warning", "low",
                                  f"GOES motion: score={score:.3f} < 0.30 (low-contrast scene)",
                                  endpoint))
        else:
            checks.append(finding("goes_motion.score", "ok", "ok",
                                  f"GOES motion: score={score:.3f}", endpoint))

        confidence = payload.get("confidence")
        if confidence in {"high", "medium"}:
            checks.append(finding("goes_motion.confidence", "ok", "ok",
                                  f"GOES motion: confidence={confidence}", endpoint))
        else:
            checks.append(finding("goes_motion.confidence", "warning", "low",
                                  f"GOES motion: confidence={confidence or 'missing'}",
                                  endpoint))

        motion = payload.get("motion")
        u = motion.get("u_kmh") if isinstance(motion, dict) else None
        v = motion.get("v_kmh") if isinstance(motion, dict) else None
        if (
            isinstance(u, bool)
            or isinstance(v, bool)
            or not isinstance(u, (int, float))
            or not isinstance(v, (int, float))
            or not math.isfinite(u)
            or not math.isfinite(v)
        ):
            checks.append(finding("goes_motion.vector", "critical", "invalid",
                                  "GOES motion: u_kmh/v_kmh missing or non-finite", endpoint))
        elif math.hypot(u, v) < 0.1:
            checks.append(finding("goes_motion.vector", "warning", "calm",
                                  "GOES motion: vector is calm (<0.1 km/h)", endpoint))
        else:
            checks.append(finding("goes_motion.vector", "ok", "ok",
                                  f"GOES motion: speed={math.hypot(u, v):.1f} km/h", endpoint))
    return checks


def archive_checks(
    response: FetchResult,
    now: datetime,
    max_age_minutes: float,
    min_recent_coverage: float,
    endpoint: str,
) -> list[dict[str, Any]]:
    """Monitor that the shadow-season snapshot recorder is still running."""
    if not response.ok:
        return [finding("archive.fetch", "critical", "error",
                        f"shadow-status probe failed: {response.error}", endpoint)]
    payload = response.payload
    if not isinstance(payload, dict):
        return [finding("archive.schema", "critical", "invalid",
                        "shadow-status payload is not a JSON object", endpoint)]
    checks: list[dict[str, Any]] = []
    status = payload.get("status")
    if status == "ok":
        checks.append(finding("archive.status", "ok", "ok",
                              f"shadow archive: status=ok", endpoint))
    elif status == "empty":
        checks.append(finding("archive.status", "critical", "missing",
                              "shadow archive: status=empty (no snapshots)", endpoint))
    else:
        checks.append(finding("archive.status", "warning", "unknown",
                              f"shadow archive: status={status!r}", endpoint))

    fresh = freshness(
        "archive.freshness",
        endpoint,
        payload.get("last_utc"),
        max_age_minutes * 60.0,
        now,
        "shadow archive last_utc",
    )
    if fresh.get("state") == "stale":
        fresh["level"] = "critical"
        fresh["detail"] += " (snapshot recorder stalled)"
    checks.append(fresh)

    recent = payload.get("recent_24h")
    if isinstance(recent, dict):
        coverage = recent.get("coverage")
        if isinstance(coverage, (int, float)) and not isinstance(coverage, bool):
            if coverage < min_recent_coverage:
                checks.append(finding(
                    "archive.recent_coverage", "warning", "degraded",
                    f"shadow archive recent 24h coverage {coverage:.3f} < {min_recent_coverage:.2f}",
                    endpoint,
                ))
            else:
                checks.append(finding(
                    "archive.recent_coverage", "ok", "ok",
                    f"shadow archive recent 24h coverage {coverage:.3f}",
                    endpoint,
                ))
        else:
            checks.append(finding("archive.recent_coverage", "warning", "unknown",
                                  "shadow archive recent_24h.coverage missing", endpoint))
    else:
        checks.append(finding("archive.recent_coverage", "warning", "unknown",
                              "shadow archive recent_24h block missing", endpoint))
    return checks


def ecmwf_checks(
    response: FetchResult,
    now: datetime,
    max_age_hours: float,
    endpoint: str,
) -> list[dict[str, Any]]:
    if not response.ok:
        return [finding("ecmwf.fetch", "critical", "error",
                        f"ECMWF probe failed: {response.error}", endpoint)]
    payload = response.payload
    if not isinstance(payload, dict):
        return [finding("ecmwf.schema", "critical", "invalid",
                        "ECMWF payload is not a JSON object", endpoint)]

    status = payload.get("status")
    label = "ECMWF Open Data"
    if status in {"fetch_ok", "probe_decoded", "ok"}:
        status_finding = finding("ecmwf.status", "ok", "ok",
                                 f"{label}: status={status}", endpoint)
    elif status == "probe_manifest_only":
        status_finding = finding("ecmwf.status", "warning", "degraded",
                                 f"{label}: status=probe_manifest_only "
                                 "(manifest only; GRIB decode unavailable)", endpoint)
    elif status == "pending":
        status_finding = finding("ecmwf.status", "warning", "missing",
                                 f"{label}: status=pending (artifact absent; probe not wired)",
                                 endpoint)
    elif status in {"no_cycles_found", "network_unavailable", "probe_decode_failed",
                    "unavailable"}:
        status_finding = finding("ecmwf.status", "warning", "degraded",
                                 f"{label}: status={status}", endpoint)
    elif isinstance(status, str) and status:
        status_finding = finding("ecmwf.status", "warning", "unknown",
                                 f"{label}: status={status} (unrecognised)", endpoint)
    else:
        status_finding = finding("ecmwf.status", "warning", "unknown",
                                 f"{label}: status missing; not assumed healthy", endpoint)

    checks = [status_finding]
    if status != "pending":
        checks.append(freshness(
            "ecmwf.freshness",
            endpoint,
            payload.get("cycle_utc"),
            max_age_hours * 3600.0,
            now,
            f"{label} cycle_utc",
        ))
    return checks


def wake_low_finding(value: Any, endpoint: str) -> dict[str, Any]:
    if value == "insufficient_data":
        return finding("wake_low.status", "warning", "unknown",
                       "wake_low_status=insufficient_data (not evaluable; warning, not failure)",
                       endpoint)
    if value in {"not_detected", "detected", "triggered", "ok"}:
        return finding("wake_low.status", "ok", "ok",
                       f"wake_low_status={value}", endpoint)
    if value is None or value == "":
        return finding("wake_low.status", "warning", "unknown",
                       "wake_low_status missing; not assessed", endpoint)
    return finding("wake_low.status", "warning", "unknown",
                   f"wake_low_status={value} (unrecognised)", endpoint)


def evaluate(
    responses: dict[str, FetchResult],
    now: datetime,
    thresholds: dict[str, float],
) -> dict[str, Any]:
    checks: list[dict[str, Any]] = []

    health_response = responses.get("health", FetchResult(False, None, None, "not probed"))
    health_findings, health_exposes_wake_low = health_checks(health_response, "/health")
    checks.extend(health_findings)

    checks.extend(source_checks(
        responses.get("sources", FetchResult(False, None, None, "not probed")),
        now,
        thresholds,
        "/api/sources",
    ))

    checks.extend(goes_checks(
        responses.get("goes_products", FetchResult(False, None, None, "not probed")),
        now,
        thresholds["goes_max_age_minutes"],
        "/api/goes/products.json",
        "goes_products",
        "GOES products",
    ))
    checks.extend(goes_checks(
        responses.get("goes_numeric", FetchResult(False, None, None, "not probed")),
        now,
        thresholds["goes_max_age_minutes"],
        "/api/goes/numeric.json",
        "goes_numeric",
        "GOES numeric",
    ))
    checks.extend(goes_motion_checks(
        responses.get("goes_motion", FetchResult(False, None, None, "not probed")),
        now,
        thresholds["goes_motion_max_age_minutes"],
        "/api/goes/motion.json",
    ))
    checks.extend(archive_checks(
        responses.get("shadow_status", FetchResult(False, None, None, "not probed")),
        now,
        thresholds["archive_max_age_minutes"],
        thresholds["archive_min_recent_coverage"],
        "/api/nowcast/shadow-status",
    ))
    checks.extend(ecmwf_checks(
        responses.get("ecmwf", FetchResult(False, None, None, "not probed")),
        now,
        thresholds["ecmwf_max_age_hours"],
        "/api/nwp/ecmwf.json",
    ))

    if health_exposes_wake_low:
        wake_value = health_response.payload.get("wake_low_status")
        checks.append(wake_low_finding(wake_value, "/health"))
    else:
        stations = responses.get("stations")
        if stations is None:
            checks.append(finding("wake_low.status", "warning", "unknown",
                                  "wake-low status not exposed; not assessed",
                                  STATIONS_ENDPOINT))
        elif not stations.ok:
            checks.append(finding("wake_low.status", "warning", "unknown",
                                  f"supplemental stations probe failed ({stations.error}); "
                                  "wake-low not assessed (not critical)",
                                  STATIONS_ENDPOINT))
        elif not isinstance(stations.payload, dict):
            checks.append(finding("wake_low.status", "warning", "unknown",
                                  "stations payload is not an object; wake-low not assessed",
                                  STATIONS_ENDPOINT))
        else:
            checks.append(wake_low_finding(
                stations.payload.get("wake_low_status"),
                STATIONS_ENDPOINT,
            ))

    critical = sum(1 for check in checks if check["level"] == "critical")
    warnings = sum(1 for check in checks if check["level"] == "warning")
    if critical:
        status = "critical"
    elif warnings:
        status = "degraded"
    else:
        status = "ok"
    return {
        "summary": {
            "ok": status == "ok",
            "status": status,
            "critical": critical,
            "warnings": warnings,
            "checks": len(checks),
        },
        "checks": checks,
    }


def exit_code(result: dict[str, Any], strict: bool) -> int:
    summary = result["summary"]
    if summary["critical"]:
        return 1
    if summary["warnings"]:
        return 1 if strict else 2
    return 0


def build_result(
    responses: dict[str, FetchResult],
    now: datetime,
    thresholds: dict[str, float],
    base_url: str,
    timeout: float,
) -> dict[str, Any]:
    evaluated = evaluate(responses, now, thresholds)
    endpoints: dict[str, dict[str, Any]] = {
        name: {"path": path, "required": True} for name, path in REQUIRED_ENDPOINTS
    }
    endpoints["stations"] = {"path": STATIONS_ENDPOINT, "required": False}
    return {
        "monitor": "ara-alert-source-monitor",
        "schema_version": 1,
        "generated_utc": iso_utc(now),
        "base_url": base_url,
        "timeout_seconds": timeout,
        "thresholds": dict(thresholds),
        "endpoints": endpoints,
        "summary": evaluated["summary"],
        "checks": evaluated["checks"],
    }


def fetch_all(base_url: str, timeout: float) -> dict[str, FetchResult]:
    responses: dict[str, FetchResult] = {}
    for name, path in REQUIRED_ENDPOINTS:
        responses[name] = fetch_json(base_url, path, timeout)

    # The Rust local server exposes /health; the public Cloudflare Pages
    # deployment exposes the same payload at /api/health.
    if not responses["health"].ok and responses["health"].status == 404:
        fallback = fetch_json(base_url, HEALTH_FALLBACK_ENDPOINT, timeout)
        if fallback.ok:
            responses["health"] = fallback

    health_payload = responses["health"].payload
    health_has_wake_low = (
        responses["health"].ok
        and isinstance(health_payload, dict)
        and "wake_low_status" in health_payload
    )
    if not health_has_wake_low:
        responses["stations"] = fetch_json(base_url, STATIONS_ENDPOINT, timeout)
    return responses


def emit(result: dict[str, Any], as_json: bool) -> None:
    if as_json:
        print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
        if result["summary"]["status"] != "ok":
            print(
                f"monitor sources: {result['summary']['status'].upper()} "
                f"({result['summary']['critical']} critical, "
                f"{result['summary']['warnings']} warnings)",
                file=sys.stderr,
            )
        return

    summary = result["summary"]
    print(
        f"monitor sources: {summary['status'].upper()} · {result['base_url']} · "
        f"{summary['checks']} checks · {summary['critical']} critical, "
        f"{summary['warnings']} warnings"
    )
    tags = {"ok": "PASS", "warning": "WARN", "critical": "FAIL"}
    for check in result["checks"]:
        print(f"{tags[check['level']]:4} {check['check']:34} {check['detail']}")
    if summary["status"] != "ok":
        print(
            f"monitor sources: {summary['status'].upper()} "
            f"({summary['critical']} critical, {summary['warnings']} warnings)"
        )


def dry_run_plan(base_url: str, timeout: float, thresholds: dict[str, float]) -> dict[str, Any]:
    endpoints = [{"id": name, "path": path, "required": True}
                 for name, path in REQUIRED_ENDPOINTS]
    endpoints.append({"id": "stations", "path": STATIONS_ENDPOINT, "required": False})
    return {
        "monitor": "ara-alert-source-monitor",
        "dry_run": True,
        "network": False,
        "base_url": base_url,
        "timeout_seconds": timeout,
        "thresholds": dict(thresholds),
        "endpoints": endpoints,
    }


def emit_dry_run(plan: dict[str, Any], as_json: bool) -> None:
    if as_json:
        print(json.dumps(plan, ensure_ascii=False, separators=(",", ":")))
        return
    print(f"monitor sources: DRY RUN (no network) · {plan['base_url']}")
    print(f"timeout: {plan['timeout_seconds']} s")
    print("endpoints:")
    for endpoint in plan["endpoints"]:
        suffix = "required" if endpoint["required"] else "supplemental"
        print(f"  {endpoint['path']} ({suffix})")
    print("thresholds:")
    print(f"  GFS last_ok_utc <= {plan['thresholds']['nwp_gfs_max_age_hours']} h")
    print(f"  GEFS last_ok_utc <= {plan['thresholds']['nwp_gefs_max_age_hours']} h")
    print(f"  GOES frame_utc <= {plan['thresholds']['goes_max_age_minutes']} min")
    print(f"  GOES motion generated_utc <= {plan['thresholds']['goes_motion_max_age_minutes']} min")
    print(f"  Shadow archive last_utc <= {plan['thresholds']['archive_max_age_minutes']} min, recent 24h coverage >= {plan['thresholds']['archive_min_recent_coverage']:.2f}")
    print(f"  ECMWF cycle_utc <= {plan['thresholds']['ecmwf_max_age_hours']} h")
    print("wake-low insufficient_data is a warning, not a critical failure")


def _healthy_responses(now: datetime) -> dict[str, FetchResult]:
    def at(minutes_ago: float) -> str:
        return iso_utc(now - timedelta(minutes=minutes_ago))

    return {
        "health": FetchResult(True, 200, {
            "status": "ok",
            "service": "ara-alert-mvp",
            "shadow_mode": True,
            "kill_switch": False,
        }, ""),
        "sources": FetchResult(True, 200, [
            {"id": "nwp_gfs", "status": "live", "last_ok_utc": at(120)},
            {"id": "nwp_gefs", "status": "live", "last_ok_utc": at(150)},
        ], ""),
        "goes_products": FetchResult(True, 200, {
            "product": "goes19_quantitative_products",
            "status": "ok",
            "generated_utc": at(9),
            "frame_utc": at(10),
        }, ""),
        "goes_numeric": FetchResult(True, 200, {
            "product": "goes19_numeric_grid",
            "status": "ok",
            "generated_utc": at(9),
            "frame_utc": at(10),
        }, ""),
        "goes_motion": FetchResult(True, 200, {
            "schema": "ara-alert/nowcast-optical-flow/v0",
            "status": "research-not-integrated",
            "generated_utc": at(2),
            "score": 0.94,
            "peak_margin": 0.12,
            "confidence": "high",
            "motion": {"u_kmh": 22.0, "v_kmh": -8.0, "speed_kmh": 23.4},
        }, ""),
        "shadow_status": FetchResult(True, 200, {
            "schema": "ara-alert/shadow-status/v1",
            "status": "ok",
            "last_utc": at(2),
            "recent_24h": {"n_snapshots": 144, "coverage": 0.98},
        }, ""),
        "ecmwf": FetchResult(True, 200, {
            "status": "fetch_ok",
            "generated_utc": at(30),
            "cycle_utc": at(600),
        }, ""),
        "stations": FetchResult(True, 200, {
            "wake_low_status": "not_detected",
        }, ""),
    }


def _check(result: dict[str, Any], check_id: str) -> dict[str, Any]:
    for item in result["checks"]:
        if item["check"] == check_id:
            return item
    raise AssertionError(f"missing check {check_id!r}; got "
                         f"{[item['check'] for item in result['checks']]}")


def selftest() -> int:
    """Exercise evaluation and exit codes with simulated responses. No network."""
    now = datetime(2026, 12, 12, 3, 0, tzinfo=timezone.utc)
    thresholds = dict(DEFAULT_THRESHOLDS)
    scenarios = 0

    def run(responses: dict[str, FetchResult]) -> dict[str, Any]:
        return evaluate(responses, now, thresholds)

    try:
        # 1. Healthy baseline.
        responses = _healthy_responses(now)
        result = run(responses)
        assert result["summary"]["status"] == "ok", result["summary"]
        assert exit_code(result, strict=False) == 0
        assert exit_code(result, strict=True) == 0
        scenarios += 1

        # 2. Stale GOES products: warning, strict escalates.
        responses = _healthy_responses(now)
        responses["goes_products"].payload["frame_utc"] = iso_utc(now - timedelta(minutes=45))
        result = run(responses)
        check = _check(result, "goes_products.freshness")
        assert check["state"] == "stale" and check["level"] == "warning", check
        assert exit_code(result, strict=False) == 2
        assert exit_code(result, strict=True) == 1
        scenarios += 1

        # 3. Pending GOES numeric: missing warning, not critical.
        responses = _healthy_responses(now)
        responses["goes_numeric"].payload = {
            "status": "pending",
            "note": "No quantitative GOES numeric grid yet.",
        }
        result = run(responses)
        check = _check(result, "goes_numeric.status")
        assert check["state"] == "missing" and check["level"] == "warning", check
        assert result["summary"]["critical"] == 0
        scenarios += 1

        # 4. Stale GFS, fresh GEFS.
        responses = _healthy_responses(now)
        responses["sources"].payload[0]["last_ok_utc"] = iso_utc(now - timedelta(hours=9))
        result = run(responses)
        check = _check(result, "sources.gfs.freshness")
        assert check["state"] == "stale" and check["level"] == "warning", check
        assert _check(result, "sources.gefs.freshness")["level"] == "ok"
        scenarios += 1

        # 5. Stale ECMWF: warning only, no alert impact.
        responses = _healthy_responses(now)
        responses["ecmwf"].payload["cycle_utc"] = iso_utc(now - timedelta(hours=25))
        result = run(responses)
        check = _check(result, "ecmwf.freshness")
        assert check["state"] == "stale" and check["level"] == "warning", check
        assert result["summary"]["critical"] == 0
        scenarios += 1

        # 6. Wake-low insufficient_data: warning, not failure.
        responses = _healthy_responses(now)
        responses["stations"].payload["wake_low_status"] = "insufficient_data"
        result = run(responses)
        check = _check(result, "wake_low.status")
        assert check["level"] == "warning", check
        assert "insufficient_data" in check["detail"]
        assert result["summary"]["critical"] == 0
        scenarios += 1

        # 7. Unhealthy /health: critical and exit 1 even without --strict.
        responses = _healthy_responses(now)
        responses["health"].payload["status"] = "down"
        result = run(responses)
        assert _check(result, "health.status")["level"] == "critical"
        assert exit_code(result, strict=False) == 1
        scenarios += 1

        # 8. Missing GFS source entry: unknown, not fabricated stale.
        responses = _healthy_responses(now)
        responses["sources"].payload = [entry for entry in responses["sources"].payload
                                        if entry["id"] != "nwp_gfs"]
        result = run(responses)
        check = _check(result, "sources.gfs.freshness")
        assert check["state"] == "unknown" and check["level"] == "warning", check
        assert "stale" not in check["detail"].lower()
        scenarios += 1

        # 9. Invalid JSON on a required endpoint: critical.
        responses = _healthy_responses(now)
        responses["goes_products"] = FetchResult(False, 200, None, "invalid JSON: simulated")
        result = run(responses)
        assert _check(result, "goes_products.fetch")["level"] == "critical"
        assert exit_code(result, strict=False) == 1
        scenarios += 1

        # 10. Future timestamp: clock-skew warning, not fresh/stale.
        responses = _healthy_responses(now)
        responses["goes_products"].payload["frame_utc"] = iso_utc(now + timedelta(minutes=10))
        result = run(responses)
        check = _check(result, "goes_products.freshness")
        assert check["state"] == "unknown" and check["level"] == "warning", check
        assert "future" in check["detail"]
        scenarios += 1

        # 11. Kill switch active: critical.
        responses = _healthy_responses(now)
        responses["health"].payload["kill_switch"] = True
        result = run(responses)
        assert _check(result, "health.kill_switch")["level"] == "critical"
        assert exit_code(result, strict=False) == 1
        scenarios += 1

        # 12. Supplemental stations failure: warning, never critical.
        responses = _healthy_responses(now)
        del responses["stations"]
        result = run(responses)
        check = _check(result, "wake_low.status")
        assert check["level"] == "warning", check
        assert result["summary"]["critical"] == 0
        scenarios += 1

        # 13. Dry-run plan performs no network work.
        plan = dry_run_plan("http://127.0.0.1:8766", 10.0, thresholds)
        assert plan["dry_run"] is True and plan["network"] is False
        assert plan["thresholds"]["goes_max_age_minutes"] == 40.0
        assert plan["thresholds"]["goes_motion_max_age_minutes"] == 40.0
        scenarios += 1

        # 14. Missing optical-flow artifact is critical (the nowcast scheduler
        # must have produced it; pending is not treated as healthy).
        responses = _healthy_responses(now)
        responses["goes_motion"].payload = {"status": "pending", "note": "missing"}
        result = run(responses)
        check = _check(result, "goes_motion.status")
        assert check["level"] == "critical" and check["state"] == "missing", check
        assert result["summary"]["critical"] >= 1
        scenarios += 1

        # 15. Low-contrast optical flow is a warning, not a critical failure.
        responses = _healthy_responses(now)
        responses["goes_motion"].payload["score"] = 0.15
        responses["goes_motion"].payload["confidence"] = "low"
        result = run(responses)
        assert _check(result, "goes_motion.score")["level"] == "warning"
        assert _check(result, "goes_motion.confidence")["level"] == "warning"
        assert result["summary"]["critical"] == 0
        scenarios += 1

        # 16. Stalled shadow snapshot recorder is critical.
        responses = _healthy_responses(now)
        responses["shadow_status"].payload["last_utc"] = iso_utc(now - timedelta(minutes=60))
        result = run(responses)
        check = _check(result, "archive.freshness")
        assert check["level"] == "critical" and check["state"] == "stale", check
        assert result["summary"]["critical"] >= 1
        scenarios += 1
    except AssertionError as exc:
        print(f"monitor sources selftest: FAIL ({exc})", file=sys.stderr)
        return 1

    print(f"monitor sources selftest: OK ({scenarios} scenarios, no network)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Read-only external monitor for Ara Alert source freshness.",
    )
    parser.add_argument("--base-url", default=DEFAULT_BASE_URL,
                        help=f"API base URL (default: {DEFAULT_BASE_URL})")
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT,
                        help=f"per-request timeout in seconds (default: {DEFAULT_TIMEOUT})")
    parser.add_argument("--gfs-max-age-hours", type=float, default=8.0)
    parser.add_argument("--gefs-max-age-hours", type=float, default=8.0)
    parser.add_argument("--goes-max-age-minutes", type=float, default=40.0)
    parser.add_argument("--goes-motion-max-age-minutes", type=float, default=40.0)
    parser.add_argument("--archive-max-age-minutes", type=float, default=40.0)
    parser.add_argument("--archive-min-recent-coverage", type=float, default=0.85)
    parser.add_argument("--ecmwf-max-age-hours", type=float, default=24.0)
    parser.add_argument("--json", action="store_true", help="emit one-line JSON")
    parser.add_argument("--strict", action="store_true",
                        help="exit 1 on warnings/degradation, not only on critical failures")
    parser.add_argument("--dry-run", action="store_true",
                        help="print the plan and exit 0 without touching the network")
    parser.add_argument("--selftest", action="store_true",
                        help="run simulated responses offline and exit")
    args = parser.parse_args()

    if args.selftest:
        return selftest()

    if args.timeout <= 0:
        parser.error("--timeout must be greater than 0")
    thresholds = {
        "nwp_gfs_max_age_hours": args.gfs_max_age_hours,
        "nwp_gefs_max_age_hours": args.gefs_max_age_hours,
        "goes_max_age_minutes": args.goes_max_age_minutes,
        "goes_motion_max_age_minutes": args.goes_motion_max_age_minutes,
        "archive_max_age_minutes": args.archive_max_age_minutes,
        "archive_min_recent_coverage": args.archive_min_recent_coverage,
        "ecmwf_max_age_hours": args.ecmwf_max_age_hours,
    }
    for name, value in thresholds.items():
        if value <= 0:
            parser.error(f"{name.replace('_', '-')} must be greater than 0")

    try:
        base_url = validate_base_url(args.base_url)
    except ValueError as exc:
        print(f"monitor sources: invalid --base-url: {exc}", file=sys.stderr)
        return 2

    if args.dry_run:
        emit_dry_run(dry_run_plan(base_url, args.timeout, thresholds), args.json)
        return 0

    try:
        now = datetime.now(timezone.utc)
        responses = fetch_all(base_url, args.timeout)
        result = build_result(responses, now, thresholds, base_url, args.timeout)
        emit(result, args.json)
        return exit_code(result, args.strict)
    except Exception as exc:  # noqa: BLE001
        print(f"monitor sources: internal error: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 3


if __name__ == "__main__":
    sys.exit(main())
