#!/usr/bin/env python3
"""Public-alert governance gate.

Shadow mode is safe: the service can run, publish a read-only site and archive
evidence, but it cannot emit public alerts. Leaving shadow mode requires every
item in `docs/GOVERNANCE_READINESS.json` to be true.

Usage:
  python3 scripts/verify_governance.py --selftest
  python3 scripts/verify_governance.py
  python3 scripts/verify_governance.py --strict   # non-zero if shadow=false and gates incomplete

Exit codes:
  0  gate satisfied for the current mode
  1  public mode requested but readiness is incomplete
  2  bad command line
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
READINESS = ROOT / "docs" / "GOVERNANCE_READINESS.json"
CONFIG = ROOT / "config.yml"
DEFAULT_OUT = ROOT / "datos" / "outputs" / "governance_status.json"
REQUIRED = [
    "mou_signed",
    "institutional_host",
    "on_call_24_7",
    "slo_published",
    "sap_frozen",
    "guarani_reviewed",
    "legal_review",
    "privacy_review",
    "kill_switch_tested",
    "cap_authority_acknowledged",
]


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser()
    p.add_argument("--selftest", action="store_true")
    p.add_argument("--strict", action="store_true")
    p.add_argument("--out", default=str(DEFAULT_OUT))
    return p.parse_args(argv)


def read_shadow_mode() -> bool:
    env = os.environ.get("SHADOW_MODE")
    if env is not None:
        return env.strip().lower() in {"1", "true", "yes", "on"}
    try:
        text = CONFIG.read_text(encoding="utf-8")
    except OSError:
        return True
    match = re.search(r"^\s*shadow_mode:\s*(true|false)\b", text, re.MULTILINE)
    if not match:
        return True
    return match.group(1).lower() == "true"


def evaluate(readiness: dict, shadow: bool) -> dict:
    missing = [k for k in REQUIRED if readiness.get(k) is not True]
    public_ready = not missing
    mode_allowed = shadow or public_ready
    if shadow:
        status = "shadow"
        decision = "SAFE: public alerts disabled; readiness gaps are documented"
    elif missing:
        status = "blocked"
        decision = "BLOCKED: shadow_mode=false but readiness is incomplete"
    else:
        status = "public_ready"
        decision = "READY: all governance gates are true"
    return {
        "schema": "ara-alert/governance-status/v1",
        "generated_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "shadow_mode": shadow,
        "status": status,
        "mode_allowed": mode_allowed,
        "public_ready": public_ready,
        "missing": missing,
        "decision": decision,
        "required": REQUIRED,
    }


def write_json(payload: dict, path: str) -> None:
    out = Path(path)
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_suffix(out.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    tmp.replace(out)


def selftest() -> int:
    all_true = {k: True for k in REQUIRED}
    assert evaluate(all_true, shadow=True)["status"] == "shadow"
    assert evaluate(all_true, shadow=True)["mode_allowed"]
    assert evaluate(all_true, shadow=False)["status"] == "public_ready"
    assert evaluate(all_true, shadow=False)["public_ready"]
    partial = dict(all_true, mou_signed=False)
    blocked = evaluate(partial, shadow=False)
    assert blocked["status"] == "blocked"
    assert blocked["missing"] == ["mou_signed"]
    assert evaluate(partial, shadow=True)["status"] == "shadow"
    print("verify_governance selftest: OK")
    return 0


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.selftest:
        return selftest()
    try:
        readiness = json.loads(READINESS.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        print(f"error: cannot read {READINESS}: {exc}", file=sys.stderr)
        return 1
    shadow = read_shadow_mode()
    report = evaluate(readiness, shadow)
    write_json(report, args.out)
    print(f"governance: {report['status']} | shadow_mode={shadow} | missing={len(report['missing'])}")
    if report["missing"]:
        print("missing: " + ", ".join(report["missing"]))
    print(report["decision"])
    print(f"report: {args.out}")
    if args.strict and not report["mode_allowed"]:
        return 1
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001 - CLI boundary
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
