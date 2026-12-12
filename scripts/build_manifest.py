#!/usr/bin/env python3
"""Build MANIFEST.json and HASHES.sha256 for the 2026-12-08 case archive."""
from __future__ import annotations

import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CASE = ROOT / "auditoria" / "fase0_linea_base" / "2026-12-08"
RAW_GOES = ROOT / "datos" / "raw" / "goes19"


def sha256(path: Path, chunk: int = 1 << 20) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while block := fh.read(chunk):
            h.update(block)
    return h.hexdigest()


def rel(path: Path) -> str:
    return str(path.relative_to(ROOT))


def main() -> None:
    files = []
    for path in sorted(CASE.rglob("*")):
        if path.is_file() and path.suffix not in {".nc"} and path.name != "MANIFEST.json":
            files.append({
                "path": rel(path),
                "bytes": path.stat().st_size,
                "sha256": sha256(path),
            })

    abi = []
    for path in sorted(RAW_GOES.glob("OR_ABI-L2-CMIPF-M6C13*.nc")):
        stamp = path.name.split("_s")[1]
        year, doy, hour = stamp[:4], stamp[4:7], stamp[7:9]
        abi.append({
            "path": rel(path),
            "bytes": path.stat().st_size,
            "sha256": sha256(path),
            "s3_key": f"ABI-L2-CMIPF/{year}/{doy}/{hour}/{path.name}",
        })

    glm_files = sorted((RAW_GOES / "glm").rglob("OR_GLM-L2-LCFA*.nc"))
    glm_hashes = [(p.name, sha256(p)) for p in glm_files]
    glm_digest = hashlib.sha256(
        "".join(f"{name}:{digest}\n" for name, digest in glm_hashes).encode()
    ).hexdigest()

    figures = []
    for path in sorted((ROOT / "entregables" / "fuentes" / "figuras").rglob("*")):
        if path.is_file() and path.suffix in {".svg", ".png"}:
            figures.append({"path": rel(path), "bytes": path.stat().st_size, "sha256": sha256(path)})

    manifest = {
        "case": "2026-12-08_temporal_ASU",
        "product": "Ára Alert (www.ara-alert.com)",
        "repository": "ara-meteo-py",
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "timezone_local": "America/Asuncion (UTC-3)",
        "files": files,
        "figures": figures,
        "raw_goes": {
            "abi_c13": abi,
            "glm": {
                "n_files": len(glm_files),
                "bytes_total": sum(p.stat().st_size for p in glm_files),
                "sorted_sha256_digest": glm_digest,
            },
        },
        "sources": {
            "metar": {
                "provider": "Ogimet (mirror of WMO GTS METAR/SPECI)",
                "url": "https://www.ogimet.com/cgi-bin/getmetar",
                "retrieved_utc": "2026-12-09T15:44Z",
                "licence": "WMO GTS; attribution",
            },
            "ombg": {
                "provider": "Observatorio Meteorológico de San Lorenzo (UNA)",
                "url": "https://ombg.pol.una.py",
                "retrieved_utc": "2026-12-09T15:47Z",
                "licence": "academic/public",
            },
            "goes19": {
                "provider": "NOAA NODD (AWS Open Data)",
                "bucket": "s3://noaa-goes19",
                "retrieved_utc": "2026-12-09T15:45Z",
                "licence": "public domain",
            },
            "prensa": {
                "provider": "ABC Color, Infobae/EFE, HOY, Perspectivas, DW, Ventusky",
                "retrieved_utc": "2026-12-09T15:40Z",
                "licence": "fair use citation",
            },
        },
        "not_frozen": [
            {
                "item": "DMH CAP warnings and Aviso detail",
                "reason": "meteorologia.gov.py refused connections from the archive host (TCP reset / timeout); no public archive; Wayback only has 2026-12-02.",
                "next_step": "Request the CAP archive from DMH/DINAC under Ley 5282/2014; start a local recorder before the next season.",
            },
            {
                "item": "DMH automatic stations (EMAs), 10-min series for 2026-12-08",
                "reason": "emas/data.json exposes only the latest observation (no history).",
                "next_step": "Formal historical data request; institutional agreement.",
            },
            {
                "item": "SINARAME radar frames (Resistencia, Las Lomitas, Mercedes, Bernardo de Irigoyen)",
                "reason": "ws1.smn.gob.ar requires a short-lived JWT minted in a Cloudflare-challenged page; estaticos.smn.gob.ar returns 403; no public archive of past frames.",
                "next_step": "Agreement with SMN; headless-browser recorder + archive from day 1.",
            },
            {
                "item": "ANDE outage log (feeder-level)",
                "reason": "not published as a dataset; only press releases with aggregate numbers.",
                "next_step": "Request under Ley 5282/2014; use as impact covariate, never as trigger.",
            },
            {
                "item": "Boletín Especial PDF 20261130_BE_Tormentas",
                "reason": "host unreachable; not in Wayback.",
                "next_step": "Same as CAP request.",
            },
        ],
        "claim_audit": {
            "aviso_1396_2026": "NOT VERIFIED - no public record found; do not cite.",
            "metar_37_kmh": "MISREAD - 20 kt gust at 20:00 HOP; peak was 40 kt at 21:56 HOP.",
            "no_doppler_radar": "INCORRECT - one Doppler radar exists (San Lorenzo), out of service since May 2026.",
        },
    }

    manifest_path = CASE / "MANIFEST.json"
    if manifest_path.exists():
        try:
            previous = json.loads(manifest_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            previous = {}
        unchanged = all(
            manifest[key] == previous.get(key)
            for key in manifest
            if key != "generated_utc"
        )
        if unchanged and previous.get("generated_utc"):
            manifest["generated_utc"] = previous["generated_utc"]

    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )

    lines = [f"{f['sha256']}  {f['path']}" for f in files]
    lines += [f"{a['sha256']}  {a['path']}" for a in abi]
    (ROOT / "auditoria" / "HASHES.sha256").write_text("\n".join(lines) + "\n", encoding="utf-8")

    print(f"manifest: {len(files)} case files, {len(abi)} ABI frames, {len(glm_files)} GLM files")
    print(f"hashes:   {len(lines)} entries")


if __name__ == "__main__":
    main()
