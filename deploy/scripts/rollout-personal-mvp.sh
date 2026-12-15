#!/usr/bin/env bash
# Production Personal MVP rollout on joolio-dev (Step 4).
# Run as root after building the artifact with deploy/scripts/build-alpha-web.sh.
set -Eeuo pipefail
umask 077

[[ $EUID -eq 0 ]] || { echo "Run as root." >&2; exit 1; }
[[ $# -eq 2 ]] || { echo "Usage: $0 RELEASE ARTIFACT_DIR" >&2; exit 2; }

RELEASE="$1"
ARTIFACT="$2"
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
WEB_ENV="/etc/roxi-web/production.env"
TRANSPORT_ENV="/etc/roxi/managed-transport.env"
TRANSPORT_BIN="/usr/local/lib/roxi-transport/roxi-remote-commander"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"

[[ -x "$ARTIFACT/roxi-remote-commander" ]] || { echo "Missing artifact binary: $ARTIFACT/roxi-remote-commander" >&2; exit 1; }
[[ -f "$WEB_ENV" && -f "$TRANSPORT_ENV" ]] || { echo "Missing production env files." >&2; exit 1; }

TRUSTED_HOST="$(sed -n 's/^ROXI_WEB_TRUSTED_HOST=//p' "$WEB_ENV")"
[[ -n "$TRUSTED_HOST" ]] || { echo "Missing ROXI_WEB_TRUSTED_HOST in $WEB_ENV" >&2; exit 1; }
HTTPS_SCHEME="https"
HTTP_SCHEME="http"
ORIGIN="${HTTPS_SCHEME}://${TRUSTED_HOST}"
LOCAL_BACKEND="${HTTP_SCHEME}://192.168.50.73:18743"

upsert_env() {
    local file="$1" key="$2" val="$3"
    if grep -Eq "^${key}=" "$file"; then
        sed -i "s|^${key}=.*|${key}=${val}|" "$file"
    else
        printf '\n%s=%s\n' "$key" "$val" >> "$file"
    fi
}

echo "==> 1. Backing up production env files ($STAMP)"
cp -a "$WEB_ENV" "${WEB_ENV}.bak.${STAMP}"
cp -a "$TRANSPORT_ENV" "${TRANSPORT_ENV}.bak.${STAMP}"

echo "==> 2. Enabling explicit opt-in Personal Operations in $WEB_ENV and $TRANSPORT_ENV"
upsert_env "$WEB_ENV" "ROXI_PRODUCTION_OPERATIONS_ENABLED" "true"
upsert_env "$WEB_ENV" "ROXI_WEB_LOCAL_AUTH" "true"
upsert_env "$WEB_ENV" "ROXI_GOOGLE_ONLY" "false"
upsert_env "$WEB_ENV" "MAIL_MAILER" "log"
upsert_env "$WEB_ENV" "FEATURE_STORE" "memory"
upsert_env "$WEB_ENV" "MCP_HTTP" "true"
upsert_env "$WEB_ENV" "MCP_ALLOW_WRITES" "true"
upsert_env "$WEB_ENV" "MCP_PATH" "/mcp"
upsert_env "$WEB_ENV" "MCP_AUTHORIZATION_SERVERS" "$ORIGIN"
upsert_env "$WEB_ENV" "ROXI_MCP_OAUTH_ISSUER" "$ORIGIN"
upsert_env "$WEB_ENV" "ROXI_MCP_OAUTH_RESOURCE" "${ORIGIN}/api/mcp/projects"
sed -i '/^MCP_TOKEN=/d;/^MCP_TOKENS=/d' "$WEB_ENV"

upsert_env "$TRANSPORT_ENV" "APP_URL" "$ORIGIN"
upsert_env "$TRANSPORT_ENV" "ROXI_PRODUCTION_OPERATIONS_ENABLED" "true"
upsert_env "$TRANSPORT_ENV" "MCP_HTTP" "true"
upsert_env "$TRANSPORT_ENV" "MCP_ALLOW_WRITES" "true"
upsert_env "$TRANSPORT_ENV" "MCP_PATH" "/mcp"
upsert_env "$TRANSPORT_ENV" "MCP_AUTHORIZATION_SERVERS" "$ORIGIN"
upsert_env "$TRANSPORT_ENV" "ROXI_MCP_OAUTH_ISSUER" "$ORIGIN"
upsert_env "$TRANSPORT_ENV" "ROXI_MCP_OAUTH_RESOURCE" "${ORIGIN}/api/mcp/projects"

echo "==> 3. Staging release $RELEASE"
if [[ -d "/usr/local/lib/roxi-web/releases/$RELEASE" ]]; then
    echo "Release $RELEASE already staged; reusing existing staged directory."
else
    bash "$ROOT/deploy/scripts/install-alpha-web.sh" stage "$RELEASE" "$ARTIFACT"
fi

echo "==> 4. Backing up PostgreSQL and running all pending migrations"
bash "$ROOT/deploy/scripts/install-alpha-web.sh" migrate "$RELEASE"

echo "==> 5. Reconciling PostgreSQL role grants for roxi_commander_web and roxi_transport"
runuser -u postgres -- psql -h /var/run/postgresql -p 5432 -d roxi_remote_commander -v ON_ERROR_STOP=1 -f "$ROOT/deploy/sql/personal-mvp-grants.sql"

echo "==> 6. Updating managed transport binary atomically (keeping rollback backup)"
cp -a "$TRANSPORT_BIN" "${TRANSPORT_BIN}.bak.${STAMP}"
install -m 0755 -o root -g root "$ARTIFACT/roxi-remote-commander" "${TRANSPORT_BIN}.new.${STAMP}"
mv -f "${TRANSPORT_BIN}.new.${STAMP}" "$TRANSPORT_BIN"

echo "==> 7. Activating web/worker/scheduler release $RELEASE and restarting managed transport"
bash "$ROOT/deploy/scripts/install-alpha-web.sh" activate "$RELEASE"
systemctl restart roxi-managed-transport.service

echo "==> 8. Verifying services and HTTP/OAuth endpoints"
for svc in roxi-alpha-web.service roxi-alpha-worker.service roxi-alpha-scheduler.service roxi-managed-transport.service; do
    state="$(systemctl is-active "$svc")"
    echo "  $svc: $state"
    [[ "$state" == "active" ]]
done

bash "$ROOT/deploy/scripts/install-alpha-web.sh" console roxi:mcp:ready
curl --noproxy '*' -fsS -H "Host: ${TRUSTED_HOST}" "${LOCAL_BACKEND}/up" >/dev/null && echo "  GET /up: 200 OK"
curl --noproxy '*' -fsS -H "Host: ${TRUSTED_HOST}" "${LOCAL_BACKEND}/.well-known/oauth-authorization-server" | head -c 240 && echo ""
curl --noproxy '*' -fsS -H "Host: ${TRUSTED_HOST}" "${LOCAL_BACKEND}/.well-known/oauth-protected-resource/api/mcp/projects" | head -c 240 && echo ""
echo "==> Rollout complete! Next interactive steps:"
echo "  1) Admit owner:   bash $ROOT/deploy/scripts/install-alpha-web.sh console roxi:mcp:admit-owner"
echo "  2) Register MCP:  bash $ROOT/deploy/scripts/install-alpha-web.sh console roxi:mcp:client:register"
