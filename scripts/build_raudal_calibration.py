#!/usr/bin/env python3
"""build_raudal_calibration.py — Build the event/segment calibration table.

The current event catalog is locality-level and the SEN crosswalk is a screening
link, not an event coordinate. This script makes that limitation explicit: it
builds positive event→segment rows, optionally adds labelled distance controls,
and reports whether the table is ready for formal calibration.

Outputs:
  datos/raudal/calibration_events.csv
  datos/outputs/raudal_calibration.json

Usage:
  python3 scripts/build_raudal_calibration.py
  python3 scripts/build_raudal_calibration.py --with-controls
  python3 scripts/build_raudal_calibration.py --reports /tmp/reports.geojson
"""

from __future__ import annotations

import argparse
import csv
import json
import hashlib
import math
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RAUDAL = ROOT / "datos" / "raudal"
OUT_CSV = RAUDAL / "calibration_events.csv"
OUT_JSON = ROOT / "datos" / "outputs" / "raudal_calibration.json"


def read_csv(path: Path) -> list[dict]:
    with path.open("r", encoding="utf-8", newline="") as handle:
        return list(csv.DictReader(handle))


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def point_segment_distance_km(lon, lat, feature) -> float:
    coords = feature.get("geometry", {}).get("coordinates") or []
    if len(coords) < 2:
        return math.inf
    x0, y0 = coords[0]
    x1, y1 = coords[-1]
    # Local equirectangular approximation; adequate for a 1–5 km search.
    scale = math.cos(math.radians(lat))
    px, py = lon * scale, lat
    ax, ay = x0 * scale, y0
    bx, by = x1 * scale, y1
    dx, dy = bx - ax, by - ay
    if dx == 0 and dy == 0:
        return math.hypot(px - ax, py - ay) * 111.32
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy)) * 111.32


def nearest_segment(lon, lat, segments) -> tuple[dict | None, float]:
    best = None
    best_distance = math.inf
    for feature in segments:
        distance = point_segment_distance_km(lon, lat, feature)
        if distance < best_distance:
            best_distance = distance
            best = feature
    return best, best_distance


def build_rows(events, crosswalk, points, segments, reports, with_controls):
    point_by_id = {f["properties"]["id"]: f for f in points}
    event_by_id = {row["event_id"]: row for row in events}
    rows = []
    matched = 0
    for link in crosswalk:
        event = event_by_id.get(link["event_id"])
        point = point_by_id.get(link["punto_id"])
        if not event or not point:
            continue
        coords = point.get("geometry", {}).get("coordinates") or []
        if len(coords) < 2:
            continue
        segment, distance = nearest_segment(coords[0], coords[1], segments)
        if not segment or distance > 3.0:
            continue
        matched += 1
        rows.append({
            "source_type": "event_crosswalk",
            "event_id": event["event_id"],
            "event_date": event["event_date"],
            "edge_id": segment["properties"]["edge_id"],
            "observed": 1,
            "label_quality": "screening_barrio_to_sen",
            "distance_km": round(distance, 2),
            "impact_level": event.get("impact_level"),
            "locality": event.get("locality"),
            "hazard": "raudal",
            "water_depth_cm": "",
            "impassable": "",
            "source_url": event.get("source_url"),
            "notes": "Nearest segment to the linked SEN point; not an event coordinate.",
        })
        if with_controls:
            for feature in segments:
                midpoint = feature["geometry"]["coordinates"][0]
                control_distance = point_segment_distance_km(
                    midpoint[0], midpoint[1], feature
                )
                if control_distance < 2.0:
                    continue
                edge_hash = int(hashlib.sha1(
                    feature["properties"]["edge_id"].encode()
                ).hexdigest()[:8], 16)
                event_hash = int(hashlib.sha1(
                    event["event_id"].encode()
                ).hexdigest()[:8], 16)
                if edge_hash % 97 != event_hash % 97:
                    continue
                rows.append({
                    "source_type": "distance_control",
                    "event_id": event["event_id"],
                    "event_date": event["event_date"],
                    "edge_id": feature["properties"]["edge_id"],
                    "observed": 0,
                    "label_quality": "assumed_negative",
                    "distance_km": round(control_distance, 2),
                    "impact_level": "none",
                    "locality": event.get("locality"),
                    "hazard": "raudal",
                    "water_depth_cm": "",
                    "impassable": "",
                    "source_url": event.get("source_url"),
                    "notes": "Distance control; assumes no impact without ground truth.",
                })

    for report in reports:
        props = report.get("properties") or report
        hazard = props.get("hazard")
        if hazard not in ("raudal", "sin_raudal"):
            continue
        lon = props.get("approx_lon")
        lat = props.get("approx_lat")
        if lon is None or lat is None:
            continue
        segment, distance = nearest_segment(float(lon), float(lat), segments)
        if not segment or distance > 3.0:
            continue
        is_negative = hazard == "sin_raudal"
        rows.append({
            "source_type": "citizen_negative_control" if is_negative else "citizen_report",
            "event_id": props.get("id") or props.get("event_id") or "",
            "event_date": (props.get("timestamp_utc") or "")[:10],
            "edge_id": segment["properties"]["edge_id"],
            "observed": 0 if is_negative else 1,
            "label_quality": "citizen_negative_control" if is_negative else "citizen_report",
            "distance_km": round(distance, 2),
            "impact_level": "none" if is_negative else (props.get("severity") or "unknown"),
            "locality": props.get("locality") or props.get("dept_id") or "",
            "hazard": hazard,
            "water_depth_cm": 0 if is_negative else (props.get("water_depth_cm") or ""),
            "impassable": False if is_negative else props.get("impassable"),
            "source_url": "",
            "notes": props.get("note") or "",
        })
    return rows, matched


def main() -> int:
    parser = argparse.ArgumentParser(description="Build the raudal calibration table")
    parser.add_argument("--with-controls", action="store_true",
                        help="add labelled distance controls (assumed negatives)")
    parser.add_argument("--reports", type=Path,
                        help="optional GeoJSON with citizen reports")
    args = parser.parse_args()

    events = read_csv(RAUDAL / "real_events.csv")
    crosswalk = read_csv(RAUDAL / "sen_event_crosswalk.csv")
    points = read_json(RAUDAL / "sen_critical_points.geojson")["features"]
    segments = read_json(RAUDAL / "mburicao_segments.geojson")["features"]
    reports = []
    if args.reports and args.reports.exists():
        payload = read_json(args.reports)
        reports = payload.get("features", payload if isinstance(payload, list) else [])

    rows, matched = build_rows(
        events, crosswalk, points, segments, reports, args.with_controls
    )
    positive = [row for row in rows if row["observed"] == 1]
    negative = [row for row in rows if row["observed"] == 0]
    ready = len({row["event_id"] for row in positive}) >= 30 and len(negative) >= 30

    fields = [
        "source_type", "event_id", "event_date", "edge_id", "observed",
        "label_quality", "distance_km", "impact_level", "locality", "hazard",
        "water_depth_cm", "impassable", "source_url", "notes",
    ]
    OUT_CSV.parent.mkdir(parents=True, exist_ok=True)
    with OUT_CSV.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        writer.writerows(rows)

    summary = {
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "n_events": len(events),
        "n_crosswalk": len(crosswalk),
        "n_matched_events": matched,
        "n_positive_segments": len(positive),
        "n_negative_controls": len(negative),
        "n_unique_events": len({row["event_id"] for row in positive}),
        "n_unique_segments": len({row["edge_id"] for row in positive}),
        "calibration_ready": ready,
        "status": "ready" if ready else "insufficient_event_truth",
        "criteria": {
            "min_events": 30,
            "min_negative_controls": 30,
        },
        "caveat": (
            "Crosswalk rows link a named barrio to the nearest SEN point and then "
            "to the nearest street segment. They are not event coordinates. "
            "Distance controls are assumed negatives and must not be used as "
            "ground truth without field verification."
        ),
    }
    OUT_JSON.parent.mkdir(parents=True, exist_ok=True)
    OUT_JSON.write_text(json.dumps(summary, indent=2, ensure_ascii=False) + "\n",
                        encoding="utf-8")
    web_dir = ROOT / "web" / "public" / "data"
    web_dir.mkdir(parents=True, exist_ok=True)
    (web_dir / "raudal_calibration.json").write_text(
        json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (web_dir / "raudal_calibration_events.csv").write_text(
        OUT_CSV.read_text(encoding="utf-8"), encoding="utf-8"
    )
    print(f"  ✓ {OUT_CSV.relative_to(ROOT)} ({len(rows)} rows)")
    print(f"  ✓ {OUT_JSON.relative_to(ROOT)} ({summary['status']})")
    print(f"  events matched: {matched}/{len(crosswalk)}; positives: {len(positive)}; "
          f"negatives: {len(negative)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
