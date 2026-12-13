#!/usr/bin/env python3
"""Record SINARAME radar images when a token/URL is available.

SINARAME public images are token-gated and have **no public archive**. This
recorder is deliberately generic: it takes one or more image URLs (or a URL
template with `{timestamp}`), downloads them, and writes an immutable manifest
with SHA-256 hashes. It never invents a radar feed: without `SINARAME_TOKEN`
and explicit URLs it exits 2.

Usage:
  python3 scripts/record_sinarame.py --selftest
  SINARAME_TOKEN=... python3 scripts/record_sinarame.py \
      --url 'https://example/radar.png?token={token}' --out-dir datos/archive/radar

  # Several products:
  SINARAME_TOKEN=... python3 scripts/record_sinarame.py \
      --url 'https://example/rmi.png?token={token}' \
      --url 'https://example/mosaic.png?token={token}'

Exit codes:
  0  images + manifest written
  1  download failure
  2  missing token/URLs or bad command line
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_DIR = "datos/archive/radar"


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser()
    p.add_argument("--selftest", action="store_true")
    p.add_argument("--url", action="append", default=[])
    p.add_argument("--out-dir", default=DEFAULT_DIR)
    p.add_argument("--timeout", type=float, default=30.0)
    return p.parse_args(argv)


def now_stamp() -> str:
    return datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def redact(url: str) -> str:
    if "token=" in url:
        head, _, _ = url.partition("token=")
        return head + "token=REDACTED"
    return url


def filename_for(url: str, stamp: str, index: int) -> str:
    suffix = Path(url.split("?", 1)[0]).suffix or ".img"
    return f"sinarame_{stamp}_{index:02d}{suffix}"


def fetch(url: str, dest: Path, timeout: float) -> bytes:
    req = urllib.request.Request(
        url,
        headers={"User-Agent": "ara-alert-sinarame-recorder/1.0"},
    )
    with urllib.request.urlopen(req, timeout=timeout) as response:
        data = response.read()
    dest.write_bytes(data)
    return data


def selftest() -> int:
    assert redact("https://x/radar.png?token=secret") == "https://x/radar.png?token=REDACTED"
    assert filename_for("https://x/radar.png?token=s", "20261212T000000Z", 2).endswith(
        "_02.png"
    )
    assert filename_for("https://x/radar", "20261212T000000Z", 1).endswith("_01.img")
    print("record_sinarame selftest: OK")
    return 0


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.selftest:
        return selftest()
    token = os.environ.get("SINARAME_TOKEN", "")
    if not args.url:
        print("No --url supplied; nothing to record.", file=sys.stderr)
        return 2
    if not token:
        print("SINARAME_TOKEN is required for token-gated images.", file=sys.stderr)
        return 2

    out = Path(args.out_dir)
    out.mkdir(parents=True, exist_ok=True)
    stamp = now_stamp()
    manifest = {
        "schema": "ara-alert/sinarame-archive/v1",
        "recorded_utc": stamp,
        "source": "SINARAME / SMN Argentina (token-gated public images)",
        "items": [],
    }
    for index, template in enumerate(args.url, start=1):
        url = template.replace("{token}", token).replace("{timestamp}", stamp)
        dest = out / filename_for(url, stamp, index)
        try:
            data = fetch(url, dest, args.timeout)
        except Exception as exc:  # noqa: BLE001 - CLI boundary
            manifest["items"].append(
                {
                    "url": redact(url),
                    "file": dest.name,
                    "status": "error",
                    "error": str(exc),
                }
            )
            continue
        manifest["items"].append(
            {
                "url": redact(url),
                "file": dest.name,
                "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
                "status": "ok",
            }
        )

    manifest_path = out / f"sinarame_manifest_{stamp}.json"
    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    ok = sum(1 for item in manifest["items"] if item["status"] == "ok")
    print(f"SINARAME: {ok}/{len(manifest['items'])} images recorded")
    print(f"manifest: {manifest_path}")
    return 0 if ok == len(manifest["items"]) and ok > 0 else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001 - CLI boundary
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
