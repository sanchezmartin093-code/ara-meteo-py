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
import struct
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "web"
PUBLIC = WEB / "public"
DOMAIN = "https://www.ara-alert.com"
INDEX = WEB / "index.html"

# Pages that must exist in the static surface.
PAGES = ["", "sobre", "metodologia", "comparativa", "verificacion", "impacto", "faq", "datos", "estado", "agentes", "accesibilidad", "privacidad"]
REQUIRED_PUBLIC = [
    "robots.txt",
    "sitemap.xml",
    "llms.txt",
    "llms-full.txt",
    "openapi.json",
    "manifest.webmanifest",
    ".well-known/agent-card.json",
    ".well-known/api-catalog",
    ".well-known/security.txt",
    ".well-known/mcp.json",
    "schemas/alert.schema.json",
    "favicon.ico",
    "favicon-48.png",
    "favicon-96.png",
    "icon-144.png",
    "icon-192.png",
    "icon-512.png",
    "icon-maskable-512.png",
    "apple-touch-icon.png",
    "og-image.png",
    "site.css",
    "_redirects",
    "_headers",
]

# Icons Google Search can index: square raster images on stable URLs. Google currently
# requires at least 8x8px (recommends larger than 48x48px) and ignores SVG favicons.
FAVICON_PNGS = {
    "favicon-48.png": 48,
    "favicon-96.png": 96,
    "icon-144.png": 144,
    "icon-192.png": 192,
    "icon-512.png": 512,
    "apple-touch-icon.png": 180,
}
FAVICON_ICO_MIN_SIDE = 48

# Machine-readable operations that agents depend on. path -> method.
REQUIRED_OPERATIONS = {
    "/api/health": "get",
    "/api/alerts.json": "get",
    "/api/alerts.cap.xml": "get",
    "/api/alerts.rss": "get",
    "/api/mvp_hourly.json": "get",
    "/api/verification": "get",
    "/api/search": "get",
    "/api/reverse": "get",
    "/api/sources": "get",
}

AI_CRAWLERS = [
    "GPTBot",
    "OAI-SearchBot",
    "ChatGPT-User",
    "PerplexityBot",
    "ClaudeBot",
    "Google-Extended",
    "CCBot",
    "Applebot-Extended",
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


def png_size(path: Path) -> tuple[int, int] | None:
    """Read width/height from a PNG IHDR chunk without extra dependencies."""
    try:
        head = path.read_bytes()[:33]
    except OSError:
        return None
    if len(head) < 24 or head[:8] != b"\x89PNG\r\n\x1a\n" or head[12:16] != b"IHDR":
        return None
    width = int.from_bytes(head[16:20], "big")
    height = int.from_bytes(head[20:24], "big")
    return width, height


def ico_sizes(path: Path) -> list[int] | None:
    """Return the square sizes stored in an ICO file (0 means 256px)."""
    try:
        data = path.read_bytes()
    except OSError:
        return None
    if len(data) < 6 or data[:4] != b"\x00\x00\x01\x00":
        return None
    count = int.from_bytes(data[4:6], "little")
    sizes: list[int] = []
    for index in range(count):
        entry = 6 + index * 16
        if len(data) < entry + 16:
            return None
        width = data[entry] or 256
        height = data[entry + 1] or 256
        if width == height:
            sizes.append(width)
    return sizes


def audit_favicon_files() -> None:
    """Google Search needs square raster icons served from stable URLs."""
    for name, expected in FAVICON_PNGS.items():
        path = PUBLIC / name
        if not path.exists():
            continue  # reported by the REQUIRED_PUBLIC loop
        size = png_size(path)
        if size is None:
            fail(f"{name}: not a valid PNG")
            continue
        width, height = size
        if width != height:
            fail(f"{name}: favicon is not square ({width}x{height})")
        if (width, height) != (expected, expected):
            fail(f"{name}: expected {expected}x{expected}, found {width}x{height}")
        if width < 48:
            warn(f"{name}: side {width}px is below the 48px Google recommends")

    sizes = ico_sizes(PUBLIC / "favicon.ico")
    if sizes is None:
        fail("favicon.ico: not a valid ICO container")
    elif not any(size >= FAVICON_ICO_MIN_SIDE for size in sizes):
        fail(f"favicon.ico: no icon of at least {FAVICON_ICO_MIN_SIDE}px (found {sizes})")
    elif ico_has_png_entries(PUBLIC / "favicon.ico"):
        fail("favicon.ico: PNG-compressed entries found; use classic BMP/DIB entries")
    else:
        for problem in ico_dib_problems(PUBLIC / "favicon.ico"):
            fail(f"favicon.ico: {problem}")


def ico_has_png_entries(path: Path) -> bool:
    """Return True if any ICO directory entry stores a PNG payload."""
    data = path.read_bytes()
    count = int.from_bytes(data[4:6], "little")
    for index in range(count):
        entry = 6 + index * 16
        offset = int.from_bytes(data[entry + 12 : entry + 16], "little")
        if data[offset : offset + 8] == b"\x89PNG\r\n\x1a\n":
            return True
    return False


def ico_dib_problems(path: Path) -> list[str]:
    """Validate BMP/DIB entry sizes and 4-byte-aligned XOR/AND masks."""
    problems: list[str] = []
    data = path.read_bytes()
    count = int.from_bytes(data[4:6], "little")
    for index in range(count):
        entry = 6 + index * 16
        w_byte, h_byte, _colors, _res, _planes, _bpp, size, offset = struct.unpack_from(
            "<BBBBHHII", data, entry
        )
        width = w_byte or 256
        height = h_byte or 256
        if offset + size > len(data) or size < 40:
            problems.append(f"entry {index} ({width}x{height}) out of bounds")
            continue
        bi_size, bi_w, bi_h, bi_planes, bi_bpp, bi_comp = struct.unpack_from(
            "<IiiHHI", data, offset
        )
        if bi_size != 40 or bi_comp != 0 or bi_planes != 1:
            problems.append(
                f"entry {index} ({width}x{height}) unexpected DIB header "
                f"(biSize={bi_size}, planes={bi_planes}, comp={bi_comp})"
            )
            continue
        if bi_w != width or bi_h != height * 2:
            problems.append(
                f"entry {index} ({width}x{height}) DIB dimensions {bi_w}x{bi_h} "
                f"(expected {width}x{height * 2})"
            )
            continue
        xor_row = ((bi_w * bi_bpp + 31) // 32) * 4
        and_row = ((bi_w + 31) // 32) * 4
        expected = 40 + xor_row * height + and_row * height
        if size != expected:
            problems.append(
                f"entry {index} ({width}x{height}@{bi_bpp}bpp) size {size}B != expected {expected}B "
                "(malformed XOR/AND mask)"
            )
    return problems


def audit_page_icons(path: Path, html: str) -> None:
    rel = path.relative_to(WEB)
    icons = re.findall(r'<link\s+rel="(?:icon|apple-touch-icon)"[^>]*>', html, re.I)
    if not icons:
        fail(f"{rel}: no <link rel=\"icon\">")
        return
    for tag in icons:
        type_attr = meta(tag, r'type="(.*?)"') or ""
        if "svg" in type_attr.lower():
            fail(f"{rel}: SVG favicon declared; Google Search ignores SVG ({tag.strip()})")
        if "?" in tag:
            fail(f"{rel}: favicon URL is not stable (query string): {tag.strip()}")
        if "icon-1024" in tag:
            warn(f"{rel}: references the 1 MB press icon as a favicon")
    if not any("/favicon.ico" in tag for tag in icons):
        fail(f"{rel}: no /favicon.ico fallback declared")
    elif "/favicon.ico" not in icons[0]:
        fail(f"{rel}: /favicon.ico must be the first declared icon")
    if not any(re.search(r'sizes="(?:48|96|192)x', tag) for tag in icons):
        fail(f"{rel}: no 48px-or-larger PNG favicon declared")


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
    if re.search(r"Disallow:\s*/\.well-known", text):
        fail("robots.txt: blocking /.well-known/ hides agent discovery documents")
    for agent in AI_CRAWLERS:
        if f"User-agent: {agent}" not in text:
            fail(f"robots.txt: no explicit policy for {agent}")
    for token in ("llms.txt", "openapi.json", "agent-card.json", "mcp.json"):
        if token not in text:
            warn(f"robots.txt: does not point to {token}")
    if "Content-Signal:" not in text:
        warn("robots.txt: no Content-Signal (AI usage) declaration")
    googlebot_image = re.search(
        r"^User-agent:\s*Googlebot-Image[ \t]*$(?:(?!^User-agent:).)*", text, re.M | re.S
    )
    if not googlebot_image or "Allow: /favicon.ico" not in googlebot_image.group(0):
        fail("robots.txt: Googlebot-Image group must explicitly allow /favicon.ico")


def audit_agent_surface() -> None:
    """Validate the B2A/A2A discovery layer: agent card, OpenAPI, catalog, MCP."""
    well_known = PUBLIC / ".well-known"

    # A2A Agent Card
    try:
        card = json.loads((well_known / "agent-card.json").read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError) as exc:
        fail(f"agent-card.json: cannot parse ({exc})")
    else:
        for key in ("name", "description", "url", "provider", "documentationUrl", "skills", "capabilities"):
            if not card.get(key):
                fail(f"agent-card.json: missing {key}")
        if not isinstance(card.get("skills"), list) or not card.get("skills"):
            fail("agent-card.json: skills must be a non-empty list")
        else:
            for skill in card["skills"]:
                for key in ("id", "name", "description", "tags"):
                    if not skill.get(key):
                        fail(f"agent-card.json: skill missing {key}")
        if "NO OFICIAL" not in json.dumps(card, ensure_ascii=False):
            fail("agent-card.json: missing the NO OFICIAL DMH-DINAC disclaimer")
        if card.get("authentication", {}).get("schemes"):
            warn("agent-card.json: authentication schemes declared; public API is unauthenticated")
        if not card.get("url", "").startswith(DOMAIN):
            fail("agent-card.json: url must be on the canonical host")

    # OpenAPI contract
    try:
        spec = json.loads((PUBLIC / "openapi.json").read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError) as exc:
        fail(f"openapi.json: cannot parse ({exc})")
    else:
        if not str(spec.get("openapi", "")).startswith("3."):
            fail("openapi.json: not an OpenAPI 3.x document")
        if not spec.get("info", {}).get("title"):
            fail("openapi.json: missing info.title")
        if not spec.get("servers"):
            fail("openapi.json: missing servers")
        paths = spec.get("paths", {})
        operation_ids: list[str] = []
        for path, method in REQUIRED_OPERATIONS.items():
            operation = paths.get(path, {}).get(method)
            if not operation:
                fail(f"openapi.json: missing {method.upper()} {path}")
                continue
            op_id = operation.get("operationId")
            if not op_id:
                fail(f"openapi.json: {method.upper()} {path} has no operationId")
            else:
                operation_ids.append(op_id)
            if operation.get("security") != []:
                fail(f"openapi.json: {method.upper()} {path} must declare security: []")
        if len(operation_ids) != len(set(operation_ids)):
            fail("openapi.json: duplicate operationId values")
        if "x-ara-alert" not in spec:
            warn("openapi.json: no x-ara-alert metadata block")

    # RFC 9727 API catalog
    try:
        catalog = json.loads((well_known / "api-catalog").read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError) as exc:
        fail(f"api-catalog: cannot parse ({exc})")
    else:
        linksets = catalog.get("linkset") or []
        if not linksets:
            fail("api-catalog: missing linkset")
        else:
            entry = linksets[0]
            if entry.get("anchor") != f"{DOMAIN}/api":
                fail("api-catalog: anchor must be https://www.ara-alert.com/api")
            descs = entry.get("service-desc") or []
            if not any(d.get("href") == f"{DOMAIN}/openapi.json" for d in descs):
                fail("api-catalog: service-desc must link to /openapi.json")

    # security.txt (RFC 9116)
    security = (well_known / "security.txt").read_text(encoding="utf-8")
    for field in ("Contact:", "Expires:", "Canonical:"):
        if field not in security:
            fail(f"security.txt: missing {field}")

    # MCP manifest
    try:
        mcp = json.loads((well_known / "mcp.json").read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError) as exc:
        fail(f"mcp.json: cannot parse ({exc})")
    else:
        transports = mcp.get("transports") or []
        if not any(str(t.get("url", "")).endswith("/mcp") for t in transports):
            fail("mcp.json: no transport pointing to /mcp")
        if not mcp.get("tools"):
            fail("mcp.json: missing tools list")
        if "NO OFICIAL" not in json.dumps(mcp, ensure_ascii=False):
            fail("mcp.json: missing the NO OFICIAL DMH-DINAC disclaimer")

    # llms.txt must expose the agent surface.
    llms = (PUBLIC / "llms.txt").read_text(encoding="utf-8")
    for token in ("Para agentes", "llms-full.txt", "openapi.json", "agent-card.json", "/mcp", "shadow_mode"):
        if token not in llms:
            fail(f"llms.txt: missing agent discovery token {token}")

    # llms-full.txt must cover every public page.
    full_path = PUBLIC / "llms-full.txt"
    if full_path.exists():
        full = full_path.read_text(encoding="utf-8")
        for page in PAGES:
            url = f"{DOMAIN}/{page + '/' if page else ''}"
            if url not in full:
                fail(f"llms-full.txt: missing page {url}")
        if "NO OFICIAL" not in full:
            fail("llms-full.txt: missing the NO OFICIAL DMH-DINAC disclaimer")
    else:
        fail("llms-full.txt: missing (run make llms-full)")

    # Agent-facing headers.
    headers = (PUBLIC / "_headers").read_text(encoding="utf-8")
    if "Access-Control-Allow-Origin: *" not in headers:
        fail("_headers: agent documents need Access-Control-Allow-Origin: *")
    if "/openapi.json" not in headers:
        warn("_headers: no explicit caching/content type for /openapi.json")

    # Schema copies served to agents must match the canonical repo schemas.
    public_schema = PUBLIC / "schemas" / "alert.schema.json"
    root_schema = ROOT / "schemas" / "alert.schema.json"
    if public_schema.exists() and root_schema.exists():
        if json.loads(public_schema.read_text(encoding="utf-8")) != json.loads(root_schema.read_text(encoding="utf-8")):
            fail("schemas/alert.schema.json: public copy drifted from schemas/ (run make sync-schemas)")

    # Version consistency between the web package and the agent documents.
    package = json.loads((WEB / "package.json").read_text(encoding="utf-8"))
    version = package.get("version")
    if version:
        for label, doc in (("agent-card.json", card if "card" in locals() else {}), ("mcp.json", mcp if "mcp" in locals() else {})):
            if doc.get("version") and doc.get("version") != version:
                warn(f"{label}: version {doc.get('version')} differs from web/package.json {version}")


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
        index_html = INDEX.read_text(encoding="utf-8")
        audit_html(INDEX, index_html, is_index=True)
        audit_page_icons(INDEX, index_html)
    else:
        fail("web/index.html: not found")

    for page in PAGES:
        if not page:
            continue
        path = PUBLIC / page / "index.html"
        if not path.exists():
            fail(f"public/{page}/index.html: not found")
            continue
        html = path.read_text(encoding="utf-8")
        audit_html(path, html)
        audit_page_icons(path, html)

    if (PUBLIC / "favicon.ico").exists():
        audit_favicon_files()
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
    if (PUBLIC / "openapi.json").exists() and (PUBLIC / ".well-known").exists():
        audit_agent_surface()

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
