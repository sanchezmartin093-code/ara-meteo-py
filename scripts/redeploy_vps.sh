#!/usr/bin/env bash
# redeploy_vps.sh — recreate the production clima-server container on the VPS.
#
# The analytical image is built by `.github/workflows/nix-build.yml` and pushed
# to GHCR as `ara-alert:latest` on every push to `main` that touches `crates/**`
# or `web/**`. This script only *deploys* that image: it pulls it, recreates the
# container with the exact env vars, bind mounts and network mode of the running
# one, checks health, and rolls back automatically when the new image does not
# come up.
#
# The container runs with `--network host` and listens on :8766; Cloudflare
# reaches it through the existing tunnel/proxy. Secrets are never printed: only
# environment variable names are echoed.
#
# Usage:
#   bash scripts/redeploy_vps.sh                  # deploy to the default host
#   bash scripts/redeploy_vps.sh --dry-run        # show the plan, change nothing
#   bash scripts/redeploy_vps.sh --verify         # only check the live contract
#   ARA_VPS_HOST=root@1.2.3.4 bash scripts/redeploy_vps.sh
#
# Requirements: ssh access to the VPS as root, `python3` and `docker` there.

set -euo pipefail

HOST="${ARA_VPS_HOST:-root@169.58.171.22}"
IMAGE="${ARA_IMAGE:-ghcr.io/sanchezmartin093-code/ara-alert:latest}"
CONTAINER="${ARA_CONTAINER:-ara-alert-api}"
PORT="${ARA_PORT:-8766}"
DRY_RUN=0
VERIFY=0

usage() {
  sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --host) HOST="$2"; shift 2 ;;
    --image) IMAGE="$2"; shift 2 ;;
    --container) CONTAINER="$2"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    --verify) VERIFY=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

echo "host:      $HOST"
echo "image:     $IMAGE"
echo "container: $CONTAINER"
echo "dry run:   $DRY_RUN"
echo "verify:    $VERIFY"

ssh -o BatchMode=yes "$HOST" \
  env IMAGE="$IMAGE" NAME="$CONTAINER" DRY="$DRY_RUN" VERIFY="$VERIFY" PORT="$PORT" \
  bash -s <<'REMOTE'
set -euo pipefail
PREV="${NAME}-prev"

python3 - "$IMAGE" "$NAME" "$DRY" "$VERIFY" "$PORT" <<'PY'
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request

image, name, dry, verify, port = (
    sys.argv[1],
    sys.argv[2],
    sys.argv[3] == "1",
    sys.argv[4] == "1",
    sys.argv[5],
)
prev = f"{name}-prev"
base = f"http://127.0.0.1:{port}"


def run(args, check=True):
    result = subprocess.run(args, capture_output=True, text=True)
    if check and result.returncode != 0:
        raise SystemExit(f"command failed: {' '.join(args)}\n{result.stderr.strip()}")
    return result


def healthy(timeout=120):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"{base}/health", timeout=5) as response:
                if response.status == 200:
                    return True
        except Exception:
            pass
        time.sleep(3)
    return False


def stations_contract(timeout=120):
    deadline = time.time() + timeout
    stations = []
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(f"{base}/api/stations/live", timeout=20) as response:
                payload = json.load(response)
            stations = payload.get("stations") or []
        except Exception:
            stations = []
        if stations:
            break
        time.sleep(4)
    if not stations:
        raise SystemExit("contract: /api/stations/live returned no stations")
    keys = set(stations[0].keys())
    with_api5 = sum(1 for station in stations if "api5_mm" in station)
    values = sum(1 for station in stations if station.get("api5_mm") is not None)
    missing = "" if "api5_mm" in keys else " (api5_mm MISSING)"
    return (
        f"{len(stations)} stations, api5_mm on {with_api5}, "
        f"non-null {values}{missing}"
    )


def artifacts_contract(timeout=20):
    """The container must see the mounted nowcast outputs and advertise them."""
    try:
        with urllib.request.urlopen(f"{base}/api/capabilities", timeout=timeout) as response:
            caps = json.load(response)
    except Exception as error:  # noqa: BLE001
        raise SystemExit(f"contract: /api/capabilities unavailable: {error}")
    nowcast = caps.get("nowcast") if isinstance(caps, dict) else None
    required = ("inputs", "deterministic", "ensemble", "sectoral")
    missing = [
        key for key in required
        if not (isinstance(nowcast, dict) and nowcast.get(key) is True)
    ]
    if missing:
        raise SystemExit("contract: missing nowcast artifacts: " + ", ".join(missing))
    for path in (
        "/api/nowcast/inputs",
        "/api/nowcast/sectoral",
        "/api/nowcast/shadow-status",
    ):
        try:
            with urllib.request.urlopen(f"{base}{path}", timeout=timeout) as response:
                if response.status != 200:
                    raise SystemExit(f"contract: {path} returned {response.status}")
        except SystemExit:
            raise
        except Exception as error:  # noqa: BLE001
            raise SystemExit(f"contract: {path} unavailable: {error}")
    return f"nowcast artifacts: {', '.join(required)} + shadow-status"


if verify:
    print("contract:", stations_contract())
    print("artifacts:", artifacts_contract())
    raise SystemExit(0)

run(["docker", "pull", image])

info = json.loads(run(["docker", "inspect", name]).stdout)[0]
env = info["Config"]["Env"]
mounts = [
    (m["Source"], m["Destination"], not m.get("RW", True))
    for m in info.get("Mounts", [])
    if m["Type"] == "bind"
]
# Production nowcast artifacts are generated by the offline pipelines on the
# host and mounted read-only where clima-server searches (`artifacts/`).
host_artifacts = "/opt/ara-alert/datos/outputs"
if os.path.isdir(host_artifacts) and all(dst != "/app/artifacts" for _, dst, _ in mounts):
    mounts.append((host_artifacts, "/app/artifacts", True))
if os.path.isdir(host_artifacts) and not any(
    pair.startswith("ARA_ARTIFACTS_DIR=") for pair in env
):
    # Checked before ARA_WEB_DIR so refreshed host artifacts win over any
    # static bundle copy (e.g. raudal_calibration.json).
    env.append("ARA_ARTIFACTS_DIR=/app/artifacts")
# Optional host-only assistant configuration (chmod 0600). Keys here override
# the old container's env so rotating OPENCODE_API_KEY or the model works on
# redeploy; values are never printed, only key names.
assistant_env_path = "/opt/ara-alert/assistant.env"
if os.path.isfile(assistant_env_path):
    assistant_pairs = {}
    with open(assistant_env_path, "r", encoding="utf-8") as handle:
        for raw_line in handle:
            line = raw_line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, value = line.split("=", 1)
            key = key.strip()
            if key:
                assistant_pairs[key] = value.strip().strip('"').strip("'")
    for key, value in assistant_pairs.items():
        env = [pair for pair in env if not pair.startswith(key + "=")]
        env.append(f"{key}={value}")
    mode = oct(os.stat(assistant_env_path).st_mode & 0o777)
    print("assistant env:", ", ".join(sorted(assistant_pairs)), f"(mode {mode})")
    if mode != "0o600":
        print("warning: /opt/ara-alert/assistant.env should be chmod 0600")

network = info["HostConfig"]["NetworkMode"]
restart = info["HostConfig"]["RestartPolicy"]["Name"] or "unless-stopped"

cmd = ["docker", "run", "-d", "--name", name, "--network", network, "--restart", restart]
for src, dst, ro in mounts:
    cmd += ["-v", f"{src}:{dst}{':ro' if ro else ''}"]
for pair in env:
    cmd += ["-e", pair]
cmd.append(image)

print("plan:", " ".join(["docker", "run", "-d", f"--name={name}", f"--network={network}"]))
print("env keys:", ", ".join(sorted({p.split('=', 1)[0] for p in env})))
print("mounts:", [(src, dst, "ro" if ro else "rw") for src, dst, ro in mounts])
if dry:
    raise SystemExit(0)

def rollback(message):
    print(message)
    run(["docker", "rm", "-f", name], check=False)
    run(["docker", "rename", prev, name], check=False)
    run(["docker", "start", name], check=False)
    raise SystemExit(1)


run(["docker", "stop", name])
run(["docker", "rename", name, prev])
try:
    started = run(cmd, check=False)
    if started.returncode != 0:
        print(started.stderr.strip())
        rollback("rollback: the new container did not start")
    if not healthy():
        print(run(["docker", "logs", name, "--tail", "40"], check=False).stdout)
        rollback("rollback: health check failed; previous container restarted")
except SystemExit:
    raise
except Exception as error:  # noqa: BLE001 - never leave the API down
    rollback(f"rollback: unexpected error: {error}")

try:
    print("contract:", stations_contract())
except Exception as error:  # noqa: BLE001 - report, do not roll back on a probe bug
    print("contract: could not verify:", error)
try:
    print("artifacts:", artifacts_contract())
except Exception as error:  # noqa: BLE001 - report, do not roll back on a probe bug
    print("artifacts contract: could not verify:", error)

previous_image = info["Image"]
run(["docker", "tag", previous_image, "ara-alert:rollback"], check=False)
run(["docker", "rm", prev], check=False)
print("deployed:", image)
print("rollback image tagged: ara-alert:rollback")
PY
REMOTE
