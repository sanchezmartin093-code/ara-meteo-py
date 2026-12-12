#!/usr/bin/env python3
"""SEO/GEO gate for the Ára Alert web product.

Validates the static surface that search engines and generative answer engines
consume: metadata, canonical URLs, structured data, sitemap, robots and llms.txt.

Usage:
    python3 scripts/verify_seo.py            # audit web/ sources
    python3 scripts/verify_seo.py --dist     # also audit a built web/dist/
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "web"
PUBLIC = WEB / "public"
DOMAIN = "https://www.ara-alert.com"
INDEX = WEB / "index.html"

# Pages that must exist in the static surface.
PAGES = ["", "sobre", "metodologia", "verificacion", "impacto", "faq", "datos", "estado", "accesibilidad", "privacidad"]
REQUIRED_PUBLIC = [
    "robots.txt",
    "sitemap.xml",
    "llms.txt",
    "manifest.webmanifest",
    "icon.svg",
    "icon-192.png",
    "icon-512.png",
    "apple-touch-icon.png",
    "favicon.ico",
    "og-image.png",
    "site.css",
    "_redirects",
    "_headers",
]

errors: list[str] = []
warnings: list[str] = []


def fail(msg: str) -> None:
    errors.append(msg)


def warn(msg: str) -> None:
    warnings.append(msg)


def meta(html: str, pattern: str) -> str | None:
    m = re.search(pattern, html, re.S | re.I)
    return m.group(1).strip() if m else None


def audit_html(path: Path, html: str, *, is_index: bool = False) -> None:
    rel = path.relative_to(WEB)
    title = meta(html, r"<title>(.*?)</title>")
    desc = meta(html, r'<meta\s+name="description"\s+content="(.*?)"')
    canonical = meta(html, r'<link\s+rel="canonical"\s+href="(.*?)"')

    if not title:
        fail(f"{rel}: missing <title>")
    elif not (15 <= len(title) <= 65):
        fail(f"{rel}: title length {len(title)} (expected 15-65)")
    if not desc:
        fail(f"{rel}: missing meta description")
    elif not (110 <= len(desc) <= 160):
        fail(f"{rel}: description length {len(desc)} (expected 110-160)")
    if not canonical:
        fail(f"{rel}: missing canonical link")
    elif not canonical.startswith(DOMAIN):
        fail(f"{rel}: canonical is not on {DOMAIN}: {canonical}")

    h1 = len(re.findall(r"<h1[\s>]", html, re.I))
    if h1 != 1:
        fail(f"{rel}: expected exactly one <h1>, found {h1}")

    if "maximum-scale" in html or "user-scalable=no" in html:
        fail(f"{rel}: viewport blocks zoom (accessibility)")

    lang = meta(html, r'<html[^>]*\slang="(.*?)"')
    if not lang:
        fail(f"{rel}: missing <html lang>")

    for raw in re.findall(r'<script type="application/ld\+json">(.*?)</script>', html, re.S):
        try:
            json.loads(raw)
        except json.JSONDecodeError as exc:
            fail(f"{rel}: invalid JSON-LD ({exc})")

    # Internal links must resolve inside the static surface.
    for href in re.findall(r'href="(/[^"#?]*)"', html):
        if href.startswith(("//", "/api/")):
            continue
        if href == "/":
            ok = INDEX.exists()
        elif href.endswith("/"):
            ok = (PUBLIC / href.strip("/") / "index.html").exists()
        else:
            ok = (PUBLIC / href.lstrip("/")).exists()
        if not ok:
            fail(f"{rel}: broken internal link {href}")

    if is_index:
        required = [
            r'property="og:title"',
            r'property="og:description"',
            r'property="og:image"',
            r'property="og:url"',
            r'name="twitter:card"',
            r'rel="manifest"',
            r'rel="icon"',
        ]
        for pattern in required:
            if not re.search(pattern, html):
                fail(f"{rel}: missing required head tag {pattern}")


def audit_sitemap() -> None:
    path = PUBLIC / "sitemap.xml"
    try:
        tree = ET.parse(path)
    except (ET.ParseError, OSError) as exc:
        fail(f"sitemap.xml: cannot parse ({exc})")
        return
    ns = {"s": "http://www.sitemaps.org/schemas/sitemap/0.9"}
    locs = [n.text or "" for n in tree.findall(".//s:loc", ns)]
    if not locs:
        fail("sitemap.xml: no <loc> entries")
    for loc in locs:
        if not loc.startswith(DOMAIN):
            fail(f"sitemap.xml: URL outside {DOMAIN}: {loc}")
            continue
        rel = loc.removeprefix(DOMAIN).strip("/")
        target = PUBLIC / rel / "index.html" if rel else INDEX
        if not target.exists():
            fail(f"sitemap.xml: URL has no page in public/: {loc}")
    for page in PAGES:
        url = f"{DOMAIN}/{page + '/' if page else ''}"
        if url not in locs:
            fail(f"sitemap.xml: missing {url}")


def audit_robots() -> None:
    path = PUBLIC / "robots.txt"
    text = path.read_text(encoding="utf-8")
    if "Sitemap:" not in text:
        fail("robots.txt: missing Sitemap directive")
    if re.search(r"Disallow:\s*/assets", text):
        fail("robots.txt: blocking /assets/ prevents rendering the SPA")
    if "User-agent: GPTBot" not in text:
        warn("robots.txt: no explicit generative-engine policy")


def audit_manifest() -> None:
    data = json.loads((PUBLIC / "manifest.webmanifest").read_text(encoding="utf-8"))
    for key in ("name", "short_name", "description", "start_url", "icons"):
        if not data.get(key):
            fail(f"manifest.webmanifest: missing {key}")
    if not any(str(i.get("sizes", "")).startswith("512") for i in data.get("icons", [])):
        fail("manifest.webmanifest: missing a 512x512 icon")
    for icon in data.get("icons", []):
        src = icon.get("src", "").lstrip("/")
        if src and not (PUBLIC / src).exists():
            fail(f"manifest.webmanifest: icon not found: {src}")


def audit_headers() -> None:
    text = (PUBLIC / "_headers").read_text(encoding="utf-8")
    if "X-Content-Type-Options: nosniff" not in text:
        fail("_headers: missing X-Content-Type-Options")
    if "/assets/*" not in text:
        warn("_headers: no long-lived cache rule for /assets/")


def audit_redirects() -> None:
    text = (PUBLIC / "_redirects").read_text(encoding="utf-8")
    if "https://ara-alert.com/*" not in text or "https://www.ara-alert.com/:splat" not in text:
        fail("_redirects: missing apex-to-www 301")


def audit_stale_domain() -> None:
    for path in list(WEB.rglob("*.html")) + list(WEB.rglob("*.txt")) + list(WEB.rglob("*.xml")):
        if "node_modules" in path.parts or "dist" in path.parts:
            continue
        if "araalert.com" in path.read_text(encoding="utf-8", errors="ignore"):
            fail(f"{path.relative_to(WEB)}: stale domain araalert.com (use www.ara-alert.com)")


def audit_dist(dist: Path) -> None:
    if not dist.exists():
        warn("web/dist/ not found; run `npm run build` in web/ to audit the build")
        return
    required = REQUIRED_PUBLIC + ["index.html"]
    for name in required:
        if not (dist / name).exists():
            fail(f"dist/: missing {name}")
    for page in PAGES:
        target = dist / page / "index.html" if page else dist / "index.html"
        if not target.exists():
            fail(f"dist/: missing page {page or '/'}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dist", action="store_true", help="also audit web/dist/")
    args = parser.parse_args()

    for name in REQUIRED_PUBLIC:
        if not (PUBLIC / name).exists():
            fail(f"public/: missing {name}")

    if INDEX.exists():
        audit_html(INDEX, INDEX.read_text(encoding="utf-8"), is_index=True)
    else:
        fail("web/index.html: not found")

    for page in PAGES:
        if not page:
            continue
        path = PUBLIC / page / "index.html"
        if not path.exists():
            fail(f"public/{page}/index.html: not found")
            continue
        audit_html(path, path.read_text(encoding="utf-8"))

    if (PUBLIC / "sitemap.xml").exists():
        audit_sitemap()
    if (PUBLIC / "robots.txt").exists():
        audit_robots()
    if (PUBLIC / "manifest.webmanifest").exists():
        audit_manifest()
    if (PUBLIC / "_headers").exists():
        audit_headers()
    if (PUBLIC / "_redirects").exists():
        audit_redirects()

    audit_stale_domain()
    if args.dist:
        audit_dist(WEB / "dist")

    for message in warnings:
        print(f"WARN  {message}")
    if errors:
        print(f"SEO/GEO gate: FAIL ({len(errors)} issue(s))")
        for message in errors:
            print(f"FAIL  {message}")
        return 1
    print("SEO/GEO gate: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
