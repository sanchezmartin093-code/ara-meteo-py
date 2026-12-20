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

import struct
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


def write_dib_ico(image: Image.Image, sizes: list[tuple[int, int]], path: Path) -> None:
    """Write a spec-compliant uncompressed BMP/DIB multi-size ICO (32-bit BGRA).

    Pillow 13's ``ICO`` writer with ``bitmap_format="bmp"`` has a bug where it
    reuses the largest entry's unpadded AND-mask byte length across every size
    (producing oversized 16x16/32x32 entries and a truncated 48x48 entry). Encoding
    the container directly guarantees exact 4-byte-aligned XOR and AND masks so
    strict parsers (including ``file(1)`` and Google's favicon crawler) accept
    every resolution.
    """
    payloads: list[tuple[int, int, bytes]] = []
    for width, height in sizes:
        rgba = image.resize((width, height), Image.LANCZOS).convert("RGBA")
        # BMP/DIB pixel rows are stored bottom-up in BGRA order.
        raw_rows: list[bytes] = []
        pixels = rgba.tobytes()
        stride = width * 4
        for y in range(height - 1, -1, -1):
            row = pixels[y * stride : (y + 1) * stride]
            bgra = bytearray(stride)
            bgra[0::4] = row[2::4]  # B
            bgra[1::4] = row[1::4]  # G
            bgra[2::4] = row[0::4]  # R
            bgra[3::4] = row[3::4]  # A
            raw_rows.append(bytes(bgra))
        xor_data = b"".join(raw_rows)

        # 1-bpp AND mask, 4-byte-aligned rows (0 = opaque pixel).
        and_row_bytes = ((width + 31) // 32) * 4
        and_data = b"\x00" * (and_row_bytes * height)

        header = struct.pack(
            "<IIIHHIIIIII",
            40,  # biSize
            width,  # biWidth
            height * 2,  # biHeight (XOR + AND)
            1,  # biPlanes
            32,  # biBitCount
            0,  # biCompression (BI_RGB)
            len(xor_data) + len(and_data),  # biSizeImage
            0,  # biXPelsPerMeter
            0,  # biYPelsPerMeter
            0,  # biClrUsed
            0,  # biClrImportant
        )
        payloads.append((width, height, header + xor_data + and_data))

    dir_header = struct.pack("<HHH", 0, 1, len(payloads))
    offset = 6 + 16 * len(payloads)
    entries: list[bytes] = []
    blobs: list[bytes] = []
    for width, height, blob in payloads:
        entries.append(
            struct.pack(
                "<BBBBHHII",
                0 if width >= 256 else width,
                0 if height >= 256 else height,
                0,  # bColorCount
                0,  # bReserved
                1,  # wPlanes
                32,  # wBitCount
                len(blob),
                offset,
            )
        )
        blobs.append(blob)
        offset += len(blob)

    path.write_bytes(dir_header + b"".join(entries) + b"".join(blobs))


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
    # Write spec-compliant uncompressed 32-bit BGRA BMP/DIB entries directly so
    # strict favicon parsers (including Googlebot-Image) decode every size cleanly.
    ico_path = PUBLIC / "favicon.ico"
    write_dib_ico(square, ICO_SIZES, ico_path)
    print(
        f"  {ico_path.name:<24} {', '.join(f'{w}x{h}' for w, h in ICO_SIZES)} "
        f"(32-bit BMP/DIB, {ico_path.stat().st_size} B)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
