#!/usr/bin/env python3
"""Production healthcheck for Ara Alert.

Checks the public site, canonical redirect, SPA fallback/404, SEO files, API,
feeds and security headers. Exits non-zero if any check fails.

Usage:
    python3 scripts/healthcheck.py
    python3 scripts/healthcheck.py --json
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = ROOT / "web" / "public"
UA = "AraAlert-Healthcheck/1.0 (+https://www.ara-alert.com/)"
SITEMAP_NS = "{http://www.sitemaps.org/schemas/sitemap/0.9}"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):  # noqa: D401
        return None


def fetch(url: str, timeout: int, follow: bool = True):
    opener = urllib.request.build_opener() if follow else urllib.request.build_opener(NoRedirect)
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    try:
        with opener.open(req, timeout=timeout) as res:
            return res.status, dict(res.headers), res.read()
    except urllib.error.HTTPError as exc:
        return exc.code, dict(exc.headers), exc.read()
    except Exception as exc:  # noqa: BLE001
        return None, {}, str(exc).encode()


def hget(headers: dict, name: str) -> str:
    for key, value in headers.items():
        if key.lower() == name.lower():
            return value
    return ""


def find_indexnow_key() -> str | None:
    for path in sorted(PUBLIC.glob("*.txt")):
        if re.fullmatch(r"[A-Za-z0-9-]{8,128}", path.stem) and path.read_text().strip() == path.stem:
            return path.stem
    return None


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", default="https://www.ara-alert.com")
    parser.add_argument("--apex", default="https://ara-alert.com")
    parser.add_argument("--timeout", type=int, default=20)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()

    base = args.base.rstrip("/")
    apex = args.apex.rstrip("/")
    results: list[dict] = []

    def check(name: str, ok: bool, detail: str = "") -> None:
        results.append({"check": name, "ok": bool(ok), "detail": detail})

    # Home and canonical.
    status, headers, body = fetch(base + "/", args.timeout)
    html = body.decode("utf-8", "replace")
    title = re.search(r"<title>(.*?)</title>", html, re.S)
    canonical = re.search(r'<link rel="canonical" href="([^"]+)"', html)
    check("home_status", status == 200, f"HTTP {status}")
    check("home_title", bool(title and "Ára Alert" in title.group(1)), title.group(1).strip() if title else "missing")
    check("home_canonical", bool(canonical and canonical.group(1).rstrip("/") == base), canonical.group(1) if canonical else "missing")
    check("home_nosniff", hget(headers, "x-content-type-options") == "nosniff", hget(headers, "x-content-type-options"))
    check("home_referrer", bool(hget(headers, "referrer-policy")), hget(headers, "referrer-policy"))
    csp = hget(headers, "content-security-policy")
    hsts = hget(headers, "strict-transport-security")
    check("home_csp", "default-src" in csp and "object-src 'none'" in csp, csp[:140] or "missing")
    check("home_hsts", "max-age=" in hsts, hsts or "missing")

    # Status, verification and impact pages.
    for path, needle, name in [
        ("/estado/", "Estado del servicio", "estado"),
        ("/verificacion/", "Verificación", "verificacion"),
        ("/impacto/", "Qué hacer", "impacto"),
        ("/accesibilidad/", "Accesibilidad", "accesibilidad"),
    ]:
        status, _, body = fetch(base + path, args.timeout)
        page_html = body.decode("utf-8", "replace")
        check(f"{name}_status", status == 200, f"HTTP {status}")
        check(f"{name}_content", needle in page_html, "content present" if needle in page_html else "missing content")

    status, headers, body = fetch(base + "/api/verification/report", args.timeout)
    try:
        report = json.loads(body)
    except json.JSONDecodeError:
        report = {}
    check("verification_report", status == 200 and "json" in hget(headers, "content-type"), f"HTTP {status}")
    check("verification_mock_flag", isinstance(report.get("mock"), bool), str(report.get("mock")))

    # SEO files.
    status, headers, body = fetch(base + "/robots.txt", args.timeout)
    robots = body.decode("utf-8", "replace")
    check("robots_status", status == 200 and "text/plain" in hget(headers, "content-type"), f"HTTP {status} {hget(headers, 'content-type')}")
    check("robots_sitemap", "Sitemap: https://www.ara-alert.com/sitemap.xml" in robots, "sitemap declared" if "Sitemap: https://www.ara-alert.com/sitemap.xml" in robots else "missing sitemap")
    check("robots_assets", "Disallow: /assets" not in robots, "assets allowed" if "Disallow: /assets" not in robots else "blocks assets")

    status, headers, body = fetch(base + "/sitemap.xml", args.timeout)
    check("sitemap_status", status == 200 and "xml" in hget(headers, "content-type"), f"HTTP {status} {hget(headers, 'content-type')}")
    try:
        root = ET.fromstring(body)
        locs = [n.text for n in root.findall(f".//{SITEMAP_NS}loc") if n.text]
        check("sitemap_urls", len(locs) >= 7, f"{len(locs)} URLs")
    except ET.ParseError as exc:
        check("sitemap_urls", False, f"XML error: {exc}")

    status, headers, body = fetch(base + "/llms.txt", args.timeout)
    llms = body.decode("utf-8", "replace")
    check("llms_status", status == 200 and "text/plain" in hget(headers, "content-type"), f"HTTP {status} {hget(headers, 'content-type')}")
    check("llms_content", llms.startswith("# Ára Alert"), "heading present" if llms.startswith("# Ára Alert") else "missing heading")

    # API and feeds.
    status, headers, body = fetch(base + "/api/health", args.timeout)
    try:
        health = json.loads(body)
    except json.JSONDecodeError:
        health = {}
    check("api_health", status == 200 and health.get("status") == "ok", f"HTTP {status}")
    check("api_shadow", health.get("shadow_mode") is True, str(health.get("shadow_mode")))
    check("api_kill_switch", isinstance(health.get("kill_switch"), bool), str(health.get("kill_switch")))

    status, headers, body = fetch(base + "/api/archive/verify", args.timeout)
    try:
        archive_verify = json.loads(body)
    except json.JSONDecodeError:
        archive_verify = {}
    check("archive_verify", status == 200 and archive_verify.get("ok") is True, f"HTTP {status}")

    # Compact map payload endpoints (the PWA's primary data path).
    status, headers, body = fetch(base + "/api/mvp_hourly.meta.json", args.timeout)
    try:
        compact_meta = json.loads(body)
    except json.JSONDecodeError:
        compact_meta = {}
    meta_obj = compact_meta.get("meta") if isinstance(compact_meta, dict) else None
    hours = meta_obj.get("forecast_hours") if isinstance(meta_obj, dict) else None
    check(
        "compact_meta",
        status == 200 and "json" in hget(headers, "content-type") and isinstance(meta_obj, dict),
        f"HTTP {status}",
    )
    check("compact_meta_hours", isinstance(hours, list) and bool(hours), str(hours)[:80])
    if isinstance(hours, list) and hours:
        hour = hours[0]
        status, headers, body = fetch(base + f"/api/mvp_hourly/frame/{hour}?domain=focus_py", args.timeout)
        check("compact_frame", status == 200 and body[:4] == b"ARAF", f"HTTP {status} bytes={len(body)}")
    status, headers, body = fetch(base + "/api/mvp_hourly/point.json?lon=-57.6&lat=-25.3", args.timeout)
    try:
        point = json.loads(body)
    except json.JSONDecodeError:
        point = {}
    check(
        "compact_point",
        status == 200 and isinstance(point, dict) and isinstance(point.get("leads"), list) and len(point["leads"]) > 0,
        f"HTTP {status}",
    )

    # Satellite optical-flow motion artifact (required by the 0-60 min nowcast).
    status, headers, body = fetch(base + "/api/goes/motion.json", args.timeout)
    try:
        motion = json.loads(body)
    except json.JSONDecodeError:
        motion = {}
    motion_obj = motion.get("motion") if isinstance(motion, dict) else None
    vector = motion_obj if isinstance(motion_obj, dict) else {}
    u = vector.get("u_kmh")
    v = vector.get("v_kmh")
    score = motion.get("score") if isinstance(motion, dict) else None
    motion_vector_ok = (
        isinstance(u, (int, float))
        and not isinstance(u, bool)
        and isinstance(v, (int, float))
        and not isinstance(v, bool)
        and isinstance(score, (int, float))
        and not isinstance(score, bool)
    )
    check(
        "goes_motion",
        status == 200
        and "json" in hget(headers, "content-type")
        and isinstance(motion, dict)
        and motion.get("status") in {"research-not-integrated", "ok"}
        and motion_vector_ok,
        f"HTTP {status} status={motion.get('status') if isinstance(motion, dict) else 'invalid'}",
    )

    # Nowcast artifacts mounted from the host outputs directory.
    status, headers, body = fetch(base + "/api/capabilities", args.timeout)
    try:
        caps = json.loads(body)
    except json.JSONDecodeError:
        caps = {}
    nowcast_caps = caps.get("nowcast") if isinstance(caps, dict) else None
    required_caps = ("inputs", "deterministic", "ensemble", "sectoral")
    missing_caps = [
        key for key in required_caps
        if not (isinstance(nowcast_caps, dict) and nowcast_caps.get(key) is True)
    ]
    check(
        "capabilities_nowcast",
        status == 200 and not missing_caps,
        f"HTTP {status} missing={','.join(missing_caps) or 'none'}",
    )
    for path, label in [
        ("/api/nowcast/inputs", "inputs"),
        ("/api/nowcast/deterministic", "deterministic"),
        ("/api/nowcast/ensemble", "ensemble"),
        ("/api/nowcast/sectoral", "sectoral"),
        ("/api/nowcast/live-verification", "live_verification"),
        ("/api/nowcast/station-verification", "station_verification"),
        ("/api/nowcast/verification", "verification"),
        ("/api/nowcast/shadow-status", "shadow_status"),
        ("/api/nowcast/p2-readiness", "p2_readiness"),
    ]:
        status, headers, body = fetch(base + path, args.timeout)
        try:
            payload = json.loads(body)
        except json.JSONDecodeError:
            payload = None
        ok = (
            status == 200
            and isinstance(payload, dict)
            and payload.get("status") != "pending"
        )
        check(f"nowcast_{label}", ok, f"HTTP {status}")

    # Public assistant contract: status only (no LLM call, no history mutation).
    status, headers, body = fetch(base + "/api/assistant/status", args.timeout)
    try:
        assistant = json.loads(body)
    except json.JSONDecodeError:
        assistant = {}
    check(
        "assistant_status",
        status == 200
        and isinstance(assistant, dict)
        and assistant.get("ok") is True
        and assistant.get("shadow_mode") is True
        and assistant.get("provider") == "opencode_go"
        and assistant.get("storage") == "sqlite_wal"
        and isinstance(assistant.get("guardrails"), dict)
        and assistant["guardrails"].get("prompt_injection") is True
        and assistant["guardrails"].get("output_policy") is True,
        f"HTTP {status} configured={assistant.get('configured') if isinstance(assistant, dict) else None} "
        f"storage={assistant.get('storage') if isinstance(assistant, dict) else None}",
    )

    status, headers, body = fetch(base + "/api/alerts.json", args.timeout)
    try:
        alerts = json.loads(body)
    except json.JSONDecodeError:
        alerts = {}
    check("api_alerts_json", status == 200 and "json" in hget(headers, "content-type"), f"HTTP {status}")
    check("api_alerts_count", isinstance(alerts.get("alerts_count"), int), str(alerts.get("alerts_count")))

    for path, kind, content_type in [
        ("/api/alerts.rss", "rss", "application/rss+xml"),
        ("/api/alerts.cap.xml", "cap", "application/cap+xml"),
    ]:
        status, headers, body = fetch(base + path, args.timeout)
        ok = status == 200 and content_type in hget(headers, "content-type")
        try:
            ET.fromstring(body)
            xml_ok = True
        except ET.ParseError:
            xml_ok = False
        check(f"{kind}_status", ok, f"HTTP {status} {hget(headers, 'content-type')}")
        check(f"{kind}_xml", xml_ok, "invalid XML" if not xml_ok else "valid")
        if kind == "cap" and xml_ok:
            xmllint = shutil.which("xmllint")
            xsd = ROOT / "schemas" / "CAP-v1.2.xsd"
            if xmllint and xsd.exists():
                with tempfile.NamedTemporaryFile(suffix=".xml", delete=False) as fh:
                    fh.write(body)
                    tmp_path = fh.name
                try:
                    proc = subprocess.run(
                        [xmllint, "--noout", "--schema", str(xsd), tmp_path],
                        capture_output=True,
                    )
                    check("cap_xsd", proc.returncode == 0,
                          (proc.stderr.decode("utf-8", "replace") or "valid")[:200])
                finally:
                    os.unlink(tmp_path)

    # 404 must be a real 404, not the SPA with 200.
    status, _, body = fetch(base + "/nope-healthcheck-12345", args.timeout)
    check("not_found", status == 404, f"HTTP {status}")

    # Apex must redirect to www.
    status, headers, _ = fetch(apex + "/", args.timeout, follow=False)
    location = hget(headers, "location")
    check("apex_redirect", status in (301, 302, 308) and location.startswith(base), f"HTTP {status} -> {location}")

    # IndexNow key.
    key = find_indexnow_key()
    if key:
        status, headers, body = fetch(f"{base}/{key}.txt", args.timeout)
        check("indexnow_key", status == 200 and body.decode("utf-8", "replace").strip() == key, f"HTTP {status}")

    for item in results:
        if args.json:
            continue
        print(("PASS " if item["ok"] else "FAIL ") + item["check"] + (f" -- {item['detail']}" if item["detail"] else ""))
    if args.json:
        print(json.dumps(results, indent=2, ensure_ascii=False))

    failed = [r for r in results if not r["ok"]]
    if failed:
        print(f"healthcheck: FAIL ({len(failed)}/{len(results)})", file=sys.stderr)
        return 1
    print(f"healthcheck: OK ({len(results)} checks)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
