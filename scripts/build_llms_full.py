#!/usr/bin/env python3
"""Build web/public/llms-full.txt from the static pages.

The file gives answer engines a single, complete, plain-text corpus of the
public site without executing JavaScript. It is deterministic: the same HTML
always produces the same output, so the SEO gate can verify it is fresh.

Usage:
    python3 scripts/build_llms_full.py          # write llms-full.txt
    python3 scripts/build_llms_full.py --check  # fail if the file is stale
"""

from __future__ import annotations

import argparse
import html
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "web"
PUBLIC = WEB / "public"
OUTPUT = PUBLIC / "llms-full.txt"
DOMAIN = "https://www.ara-alert.com"

PAGES = [
    ("", "Inicio / mapa interactivo"),
    ("sobre", "Qué es Ára Alert"),
    ("metodologia", "Metodología"),
    ("comparativa", "Comparativa regional"),
    ("verificacion", "Verificación"),
    ("impacto", "Qué hacer"),
    ("faq", "Preguntas frecuentes"),
    ("datos", "Datos y licencias"),
    ("estado", "Estado del servicio"),
    ("agentes", "API y agentes"),
    ("accesibilidad", "Accesibilidad"),
    ("privacidad", "Privacidad y descargos"),
]


def page_html(slug: str) -> Path:
    return WEB / "index.html" if not slug else PUBLIC / slug / "index.html"


def extract_main(html_text: str) -> str:
    """Return the main readable body, preferring <noscript> on the SPA shell."""
    noscript = re.search(r"<noscript>(.*?)</noscript>", html_text, re.S | re.I)
    if noscript:
        html_text = noscript.group(1)
    main = re.search(r"<main\b[^>]*>(.*?)</main>", html_text, re.S | re.I)
    if main:
        html_text = main.group(1)
    html_text = re.sub(r"<(script|style|svg|nav)\b.*?</\1>", " ", html_text, flags=re.S | re.I)

    def link(match: re.Match[str]) -> str:
        href = html.unescape(match.group(1)).strip()
        label = html.unescape(re.sub(r"<[^>]+>", "", match.group(2))).strip()
        if not label:
            return ""
        if href.startswith("/"):
            href = DOMAIN + href
        elif href.startswith("#") or href.startswith("mailto:"):
            return label
        elif not href.startswith("http"):
            return label
        return f"[{label}]({href})"

    html_text = re.sub(r'<a\b[^>]*href="([^"]*)"[^>]*>(.*?)</a>', link, html_text, flags=re.S | re.I)
    html_text = re.sub(
        r"<h([1-4])\b[^>]*>",
        lambda match: "\n" + "#" * (int(match.group(1)) + 2) + " ",
        html_text,
        flags=re.I,
    )
    html_text = re.sub(r"<br\s*/?>", "\n", html_text, flags=re.I)
    html_text = re.sub(r"</(p|h1|h2|h3|h4|li|tr|div|section|table|ul|ol|details|summary)>", "\n", html_text, flags=re.I)
    html_text = re.sub(r"<li\b[^>]*>", "- ", html_text, flags=re.I)
    html_text = re.sub(r"<t[dh]\b[^>]*>", " | ", html_text, flags=re.I)
    html_text = re.sub(r"<[^>]+>", "", html_text)
    html_text = html.unescape(html_text)
    lines = [re.sub(r"[ \t]+", " ", line).strip() for line in html_text.splitlines()]
    lines = [line for line in lines if line and line not in {"|", "-", "| |"}]
    return "\n".join(lines)


def build() -> str:
    chunks = [
        "# Ára Alert — full text for answer engines",
        "",
        "> Generated from the static pages of https://www.ara-alert.com/ by",
        "> scripts/build_llms_full.py. Do not edit by hand.",
        "",
        "Ára Alert es un proyecto abierto y experimental de nowcasting y alerta",
        "temprana de tormentas severas, viento destructivo y lluvia torrencial en",
        "todo el Paraguay (17 departamentos y Asunción). Está en fase 0 (shadow mode):",
        "no emite avisos públicos. **NO OFICIAL DMH-DINAC.** La autoridad competente",
        "es la Dirección de Meteorología e Hidrología (DMH-DINAC).",
        "",
        "Canonical: https://www.ara-alert.com/ · llms.txt: /llms.txt ·",
        "API: /openapi.json · Agentes: /agentes/",
        "",
    ]
    for slug, title in PAGES:
        path = page_html(slug)
        url = f"{DOMAIN}/{slug + '/' if slug else ''}"
        chunks.append(f"## {title}")
        chunks.append(f"URL: {url}")
        chunks.append("")
        if not path.exists():
            chunks.append(f"[Página no encontrada: {slug or '/'}]")
        else:
            chunks.append(extract_main(path.read_text(encoding="utf-8")))
        chunks.append("")
    chunks.append("## Contacto")
    chunks.append("")
    chunks.append("- Repositorio y reportes: https://github.com/sanchezmartin093-code/ara-meteo-py/issues")
    chunks.append("")
    return "\n".join(chunks).rstrip() + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="verify the file is up to date")
    args = parser.parse_args()

    content = build()
    if args.check:
        if not OUTPUT.exists():
            print("llms-full.txt: missing (run make llms-full)")
            return 1
        if OUTPUT.read_text(encoding="utf-8") != content:
            print("llms-full.txt: stale (run make llms-full)")
            return 1
        print("llms-full.txt: up to date")
        return 0

    OUTPUT.write_text(content, encoding="utf-8")
    print(f"llms-full.txt: wrote {OUTPUT.relative_to(ROOT)} ({len(content)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
