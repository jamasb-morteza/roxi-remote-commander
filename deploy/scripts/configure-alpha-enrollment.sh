#!/usr/bin/env bash
# Configure enrollment only after a verified native TLS passthrough preflight.
set -Eeuo pipefail
umask 077
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
[[ $EUID == 0 && "$(hostname -s)" == joolio-dev ]] || { echo 'Run as root on joolio-dev.' >&2; exit 1; }
[[ $# == 1 && "$1" =~ ^[a-fA-F0-9]{64}$ ]] || { echo "Usage: $0 OFFLINE_ROOT_SHA256" >&2; exit 2; }
CA=/var/lib/roxi-transport/issuer/root.der
LEAF=/var/lib/roxi-transport/tls/server.der
ENV=/etc/roxi-web/production.env
[[ -f "$ENV" && ! -L "$ENV" && "$(stat -c '%U:%G:%a' "$ENV")" == root:root:600 ]]
for unit in roxi-alpha-transport-firewall.service roxi-alpha-issuer.socket roxi-alpha-gateway.socket; do
    systemctl is-active --quiet "$unit"
done
python3 "$ROOT/deploy/scripts/verify-alpha-transport.py" --root "$CA" --leaf "$LEAF" --root-sha256 "$1" --local-only
python3 "$ROOT/deploy/scripts/verify-alpha-transport.py" --root "$CA" --leaf "$LEAF" --root-sha256 "$1"
# Atomically update only the four reviewed keys; preserve all other settings.
python3 - "$ENV" "$CA" <<'PY'
import os, pathlib, tempfile, sys
from datetime import datetime, timezone
env, ca = map(pathlib.Path, sys.argv[1:])
old = env.read_text()
required = ("APP_ENV=production", "APP_URL=https://commander.roxivia.ir", "ROXI_MANAGED_TRANSPORT_ENABLED=0", "MCP_HTTP=false", "MCP_ALLOW_WRITES=false")
if any(old.splitlines().count(line) != 1 for line in required):
    raise RuntimeError("Unexpected production safety configuration")
updates = {
    "ROXI_WEB_ENROLLMENT_ENABLED": "true",
    "ROXI_BOOTSTRAP_ROOT_HEX": ca.read_bytes().hex(),
    "ROXI_BOOTSTRAP_ISSUER_ORIGIN": "https://issuer.commander.roxivia.ir",
    "ROXI_BOOTSTRAP_GATEWAY_ORIGIN": "https://agent.commander.roxivia.ir",
}
backup = env.with_name("production.env.before-enrollment-" + datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ"))
with backup.open("x") as f:
    f.write(old)
    f.flush()
    os.fsync(f.fileno())
new = [line for line in old.splitlines() if line.split("=", 1)[0] not in updates]
new.extend(f"{k}={v}" for k,v in updates.items())
fd, tmp = tempfile.mkstemp(prefix=".production-env-", dir=env.parent)
try:
    with os.fdopen(fd, "w") as f:
        f.write("\n".join(new) + "\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, env)
    dfd = os.open(env.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(dfd)
    finally:
        os.close(dfd)
finally:
    if os.path.exists(tmp):
        os.unlink(tmp)
print(f"Prepared enrollment environment; backup: {backup}. No service restarted.")
PY
