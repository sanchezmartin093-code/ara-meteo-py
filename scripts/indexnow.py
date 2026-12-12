#!/usr/bin/env python3
"""Submit the sitemap URLs to IndexNow (Bing, Yandex, Seznam and partners)."""

from __future__ import annotations

import argparse
import json
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = ROOT / "web" / "public"
SITEMAP = PUBLIC / "sitemap.xml"
HOST = "www.ara-alert.com"
ENDPOINT = "https://api.indexnow.org/indexnow"


def find_key() -> str:
    for path in sorted(PUBLIC.glob("*.txt")):
        if re.fullmatch(r"[A-Za-z0-9-]{8,128}", path.stem) and path.read_text().strip() == path.stem:
            return path.stem
    raise SystemExit("No IndexNow key file found in web/public/")


def sitemap_urls() -> list[str]:
    ns = {"s": "http://www.sitemaps.org/schemas/sitemap/0.9"}
    tree = ET.parse(SITEMAP)
    return [n.text.strip() for n in tree.findall(".//s:loc", ns) if n.text]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    key = find_key()
    urls = sitemap_urls()
    payload = {
        "host": HOST,
        "key": key,
        "keyLocation": f"https://{HOST}/{key}.txt",
        "urlList": urls,
    }

    print(f"IndexNow: {len(urls)} URL(s), key {key}")
    for url in urls:
        print(f"  - {url}")
    if args.dry_run:
        return 0

    req = urllib.request.Request(
        ENDPOINT,
        data=json.dumps(payload).encode(),
        headers={
            "Content-Type": "application/json; charset=utf-8",
            "User-Agent": "AraAlert-IndexNow/1.0 (+https://www.ara-alert.com/)",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as res:
            print(f"IndexNow: HTTP {res.status}")
            return 0 if res.status in (200, 202) else 1
    except Exception as exc:  # noqa: BLE001
        print(f"IndexNow: error {type(exc).__name__}: {exc}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
