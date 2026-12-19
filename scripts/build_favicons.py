#!/usr/bin/env python3
"""Generate the Ára Alert favicon, PWA and social icon set from the brand master.

Single source of truth: ``web/public/logo.jpg`` (1024x1024 dark canvas). The script
crops the mark to a tight square and emits every raster size that browsers, Google
Search, iOS and Android actually request.

Google Search only accepts raster favicons (BMP, GIF, ICO, PNG, JPEG, PPM, TIFF) and
ignores SVG. The current guidelines ask for a square icon of at least 8x8px and
recommend something larger than 48x48px, served from a stable URL. That is why the
generated set centres on 96x96 / 144x144 / 192x192 PNGs plus a multi-size ICO whose
entries are standard uncompressed DIB bitmaps (the safest format for legacy crawlers
and favicon parsers), and why the site no longer ships an SVG favicon.

The icon URLs are part of a stable contract with browsers and Google: replace the
files at the same paths, never add version query strings or hashed filenames.

Usage:
    uv run --with pillow python3 scripts/build_favicons.py
"""

from __future__ import annotations

import sys
from pathlib import Path

try:
    from PIL import Image, ImageChops
except ModuleNotFoundError:  # pragma: no cover - dependency hint
    sys.exit(
        "Pillow is required. Run: uv run --with pillow python3 scripts/build_favicons.py"
    )

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = ROOT / "web" / "public"
MASTER = PUBLIC / "logo.jpg"

# Size of the square canvas around the mark, as a multiple of the mark bounding box.
CROP_PADDING = 1.12
# Android masks "maskable" icons with a circle/rounded square, so the mark must sit
# inside the 80% safe zone; extra padding keeps the cloud and the bolt intact.
MASKABLE_PADDING = 1.55

# Google Search recommends icons larger than 48x48px; browsers and the Apple/Android
# launchers use the other sizes. Keep the 48px and 144px multiples as fallbacks.
PNG_TARGETS = {
    "favicon-48.png": 48,
    "favicon-96.png": 96,
    "icon-144.png": 144,
    "icon-192.png": 192,
    "apple-touch-icon.png": 180,
    "icon-512.png": 512,
    "icon-maskable-512.png": 512,
    "icon-1024.png": 1024,
}
# Sizes emitted by the maskable icon instead of the default crop.
MASKABLE_TARGETS = {"icon-maskable-512.png"}
# Legacy URLs that Google/browsers may still have cached from earlier deploys; keep
# them alive so no crawler sees a 404 where it used to find an icon.
LEGACY_ALIASES = {"favicon-32.png": 32}
ICO_SIZES = [(16, 16), (32, 32), (48, 48)]


def mark_crop(master: Image.Image, padding: float = CROP_PADDING) -> Image.Image:
    """Return a square crop that fills the canvas with the logo mark."""
    background = master.getpixel((2, 2))
    flat = master.convert("RGB")
    diff = ImageChops.difference(flat, Image.new("RGB", flat.size, background)).convert("L")
    mask = diff.point(lambda value: 255 if value > 28 else 0)
    box = mask.getbbox()
    if box is None:
        raise SystemExit("logo.jpg: no mark found against the background")

    left, top, right, bottom = box
    side = int(round(max(right - left, bottom - top) * padding))
    cx = (left + right) / 2
    cy = (top + bottom) / 2
    half = side / 2
    # Keep the window inside the canvas without rescaling the artwork.
    x0 = max(0, min(flat.width - side, int(round(cx - half))))
    y0 = max(0, min(flat.height - side, int(round(cy - half))))
    return flat.crop((x0, y0, x0 + side, y0 + side))


def save_png(image: Image.Image, size: int, path: Path) -> None:
    resized = image.resize((size, size), Image.LANCZOS).convert("RGB")
    # Truecolor RGB only: some search favicon pipelines are stricter with
    # palette-indexed PNGs, and the flat brand colours compress well anyway.
    # Icons stay opaque because iOS rejects transparency in apple-touch-icon.
    resized.save(path, format="PNG", optimize=True, compress_level=9)
    print(f"  {path.name:<24} {size}x{size} ({path.stat().st_size // 1024 or 1} KB)")


def main() -> int:
    if not MASTER.exists():
        raise SystemExit(f"missing brand master: {MASTER.relative_to(ROOT)}")

    with Image.open(MASTER) as raw:
        master = raw.convert("RGB")
    square = mark_crop(master)
    maskable = mark_crop(master, MASKABLE_PADDING)
    print(f"master {MASTER.name} {master.size[0]}x{master.size[1]} -> crop {square.size[0]}px")

    for name, size in PNG_TARGETS.items():
        save_png(maskable if name in MASKABLE_TARGETS else square, size, PUBLIC / name)

    for name, size in LEGACY_ALIASES.items():
        save_png(square, size, PUBLIC / name)

    # Windows/legacy fallback: 16/32/48 in one file at the stable /favicon.ico URL.
    # Write classic BMP/DIB entries instead of PNG-compressed entries so that every
    # favicon crawler (including strict or older parsers) can decode the container.
    ico_path = PUBLIC / "favicon.ico"
    square.resize((48, 48), Image.LANCZOS).save(
        ico_path, format="ICO", sizes=ICO_SIZES, bitmap_format="bmp"
    )
    print(f"  {ico_path.name:<24} {', '.join(f'{w}x{h}' for w, h in ICO_SIZES)} (BMP/DIB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
