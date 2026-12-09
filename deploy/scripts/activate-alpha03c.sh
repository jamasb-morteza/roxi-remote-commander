#!/usr/bin/env bash
# Root-only, guarded ALPHA-03C production enrollment activation.
# No CA private key is read. Database changes are additive/forward-only.
set -Eeuo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
INSTALL="$ROOT/deploy/scripts/install-alpha-web.sh"
VERIFY="$ROOT/deploy/scripts/verify-alpha-transport.py"
CONFIGURE="$ROOT/deploy/scripts/configure-alpha-enrollment.sh"
BASE=/usr/local/lib/roxi-web
STATE=/var/lib/roxi-transport
ENV_FILE=/etc/roxi-web/production.env
RELEASE=alpha01-d33d1c9
EXPECTED_ROOT_SHA256="${1:-}"
EDGE_IP="${2:-192.168.50.47}"
EXPECTED_ROOT_SHA256="${EXPECTED_ROOT_SHA256,,}"
CA="$STATE/issuer/root.der"
LEAF="$STATE/tls/server.der"
BACKUP=""
OLD_RELEASE=""
CONFIGURED=0
SUCCESS=0

fail() { printf 'ALPHA-03C: %s\n' "$*" >&2; exit 1; }
[[ $EUID -eq 0 ]] || fail "Run from an authorized root shell on joolio-dev."
[[ "$(hostname -s)" == joolio-dev ]] || fail "Wrong host; expected joolio-dev."
[[ $# -ge 1 && $# -le 2 && "$EXPECTED_ROOT_SHA256" =~ ^[a-fA-F0-9]{64}$ ]] || fail "Usage: $0 OFFLINE_ROOT_SHA256 [EDGE_IP]"
[[ "$EDGE_IP" =~ ^[0-9.]+$ ]] || fail "EDGE_IP must be an IPv4 address."
python3 - "$EDGE_IP" <<'PYIP'
import ipaddress,sys
if ipaddress.ip_address(sys.argv[1]).version != 4:
    raise SystemExit("EDGE_IP must be IPv4")
PYIP
[[ -x "$INSTALL" && -x "$CONFIGURE" && -f "$VERIFY" ]] || fail "Deployment scripts are incomplete."
[[ -f "$ENV_FILE" && ! -L "$ENV_FILE" && "$(stat -c '%U:%G:%a' "$ENV_FILE")" == root:root:600 ]] || fail "Production environment file ownership/mode is unsafe."
[[ -f "$CA" && ! -L "$CA" && -f "$LEAF" && ! -L "$LEAF" ]] || fail "Managed transport public certificates are missing."
[[ -x "$BASE/releases/$RELEASE/roxi-remote-commander" && ! -L "$BASE/releases/$RELEASE" ]] || fail "Reviewed release $RELEASE is not staged."
(cd "$BASE/releases/$RELEASE" && sha256sum --strict -c SHA256SUMS >/dev/null) || fail "Staged release checksum mismatch."
[[ -L "$BASE/current" ]] || fail "No active release symlink."
OLD_TARGET="$(readlink -f "$BASE/current")"
[[ "$OLD_TARGET" == "$BASE/releases/"* && -x "$OLD_TARGET/roxi-remote-commander" ]] || fail "Active release is outside the managed release directory."
OLD_RELEASE="$(basename "$OLD_TARGET")"
[[ "$OLD_RELEASE" != "$RELEASE" ]] || fail "Target release is already active."

for unit in roxi-alpha-web.service roxi-alpha-worker.service roxi-alpha-scheduler.service roxi-alpha-transport-firewall.service roxi-alpha-issuer.socket roxi-alpha-gateway.socket; do
    systemctl is-active --quiet "$unit" || fail "Required unit is not active: $unit"
done

# Do not begin a database migration unless the exact offline Root CA is proven
# against the installed public CA and both TLS passthrough paths reject unauthenticated use.
python3 "$VERIFY" --root "$CA" --leaf "$LEAF" --root-sha256 "$EXPECTED_ROOT_SHA256" --local-only
python3 "$VERIFY" --root "$CA" --leaf "$LEAF" --root-sha256 "$EXPECTED_ROOT_SHA256" --edge "$EDGE_IP"

health_code="$(curl --noproxy '*' --fail --silent --show-error --max-time 8 \
    --resolve commander.roxivia.ir:443:"$EDGE_IP" \
    -o /dev/null -w '%{http_code}' https://commander.roxivia.ir/up)"
[[ "$health_code" == 200 ]] || fail "Existing panel pre-migration health is HTTP $health_code, expected 200."
echo "Existing panel pre-migration health: HTTP $health_code"

# Preserve the current environment for a safe code/config rollback. Migration
# backup is independently created and verified by install-alpha-web.sh migrate.
install -d -o root -g root -m 0700 /etc/roxi-web/backups
BACKUP="$(mktemp /etc/roxi-web/backups/alpha03c-env-before.XXXXXX)"
install -o root -g root -m 0600 "$ENV_FILE" "$BACKUP"
printf 'Protected environment rollback copy: %s\n' "$BACKUP"

rollback() {
    local rc=$?
    trap - ERR INT TERM
    if [[ "$CONFIGURED" == 1 && "$SUCCESS" != 1 ]]; then
        echo "ALPHA-03C failed after enrollment configuration; restoring the prior environment." >&2
        install -o root -g root -m 0600 "$BACKUP" "$ENV_FILE" || {
            echo "CRITICAL: restore $ENV_FILE from $BACKUP manually." >&2
            exit 1
        }
        local current
        current="$(readlink -f "$BASE/current" 2>/dev/null || true)"
        if [[ "$current" != "$OLD_TARGET" ]]; then
            "$INSTALL" activate "$OLD_RELEASE" || {
                echo "CRITICAL: prior release activation failed; inspect Alpha services immediately." >&2
                exit 1
            }
        fi
    fi
    exit "$rc"
}
trap rollback ERR INT TERM

echo "== 1/4 Database backup and forward migrations =="
"$INSTALL" migrate "$RELEASE"

echo "== 2/4 Verify offline CA and atomically enable managed enrollment =="
CONFIGURED=1
"$CONFIGURE" "$EXPECTED_ROOT_SHA256"

echo "== 3/4 Activate reviewed web release =="
"$INSTALL" activate "$RELEASE"

echo "== 4/4 Verify public bootstrap and native mTLS ingress =="
health_code="$(curl --noproxy '*' --fail --silent --show-error --max-time 10 \
    --resolve commander.roxivia.ir:443:"$EDGE_IP" \
    -o /dev/null -w '%{http_code}' https://commander.roxivia.ir/up)"
[[ "$health_code" == 200 ]] || fail "Activated panel health is HTTP $health_code, expected 200."
echo "Activated panel health: HTTP $health_code"
payload="$(curl --noproxy '*' --fail --silent --show-error --max-time 10 \
    --resolve commander.roxivia.ir:443:"$EDGE_IP" \
    https://commander.roxivia.ir/api/agent/v1/bootstrap)"
printf '%s' "$payload" | python3 -c '
import hashlib,json,sys
expected=sys.argv[1]
d=json.load(sys.stdin)
assert set(d)=={"root_hex","root_sha256","issuer_origin","gateway_origin"}, "unexpected bootstrap fields"
root=bytes.fromhex(d["root_hex"])
assert hashlib.sha256(root).hexdigest()==expected==d["root_sha256"], "bootstrap Root CA mismatch"
assert d["issuer_origin"]=="https://issuer.commander.roxivia.ir", "unexpected issuer origin"
assert d["gateway_origin"]=="https://agent.commander.roxivia.ir", "unexpected gateway origin"
print("Public bootstrap: exact offline Root fingerprint and both HTTPS origins verified.")
' "$EXPECTED_ROOT_SHA256"
python3 "$VERIFY" --root "$CA" --leaf "$LEAF" --root-sha256 "$EXPECTED_ROOT_SHA256" --edge "$EDGE_IP"

grep -Fxq 'MCP_HTTP=false' "$ENV_FILE" || fail "MCP HTTP must remain disabled."
grep -Fxq 'MCP_ALLOW_WRITES=false' "$ENV_FILE" || fail "MCP writes must remain disabled."
grep -Fxq 'ROXI_MANAGED_TRANSPORT_ENABLED=0' "$ENV_FILE" || fail "Legacy transport switch must remain disabled."

SUCCESS=1
trap - ERR INT TERM
echo "ALPHA-03C activation and LAN/public-edge preflight completed."
echo "Active release: $RELEASE"
echo "Protected environment backup: $BACKUP"
echo "The migration is forward-only; no destructive rollback was attempted."
echo "External Agent enrollment, browser approval and real client-certificate acceptance remain required."
