#!/usr/bin/env bash
# Run only after reviewing the deployment instructions and root-owned environment.
set -Eeuo pipefail
umask 077
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
BASE=/usr/local/lib/roxi-web
CONFIG=/etc/roxi-web
STATE=/var/lib/roxi-web
ENV_FILE="$CONFIG/production.env"
UNITS=(roxi-alpha-web.service roxi-alpha-worker.service roxi-alpha-scheduler.service)
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $EUID -eq 0 ]] || fail "Run as root."
[[ $# -ge 1 ]] || fail "Usage: $0 prepare | stage RELEASE ARTIFACT_DIR | migrate RELEASE | activate RELEASE | console COMMAND ..."
mode=$1
shift
source "$ROOT/deploy/scripts/alpha-migration-status.sh"
prepare() {
    if id roxi-web >/dev/null 2>&1 && ! id roxi_commander_web >/dev/null 2>&1 && [[ -d "$STATE" && "$(stat -c '%U' "$STATE")" == roxi-web ]]; then
        fail "Legacy preparation detected. Follow the documented account rename before prepare."
    fi
    if ! id roxi_commander_web >/dev/null 2>&1; then
        useradd --system --user-group --home-dir "$STATE" --no-create-home --shell /usr/sbin/nologin roxi_commander_web
    fi
    [[ "$(id -gn roxi_commander_web)" == roxi_commander_web && "$(getent passwd roxi_commander_web | cut -d: -f6,7)" == "$STATE:/usr/sbin/nologin" ]] || fail "Unexpected runtime identity."
    for path in "$BASE" "$BASE/releases" "$CONFIG" "$STATE" "$STATE/storage"; do
        [[ ! -L "$path" ]] || fail "Unsafe symlink: $path"
    done
    install -d -o root -g root -m 0755 "$BASE" "$BASE/releases"
    install -d -o root -g root -m 0700 "$CONFIG"
    install -d -o roxi_commander_web -g roxi_commander_web -m 0700 "$STATE" "$STATE/storage"
    if [[ ! -e "$ENV_FILE" ]]; then
        install -o root -g root -m 0600 "$ROOT/deploy/systemd/alpha-web.env.example" "$ENV_FILE"
    fi
    [[ -f "$ENV_FILE" && ! -L "$ENV_FILE" && "$(stat -c '%U:%G:%a' "$ENV_FILE")" == root:root:600 ]] || fail "Unsafe environment file."
    for unit in "${UNITS[@]}" roxi-alpha-web-firewall.service; do
        install -o root -g root -m 0644 "$ROOT/deploy/systemd/$unit" "/etc/systemd/system/$unit"
    done
    install -o root -g root -m 0600 "$ROOT/deploy/nftables/alpha-web.nft" "$CONFIG/alpha-web.nft"
    systemctl daemon-reload
}
valid_release() { [[ "$1" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]{0,79}$ ]] || fail "Invalid release identifier."; }
assert_env() {
    [[ -f "$ENV_FILE" && ! -L "$ENV_FILE" && "$(stat -c '%U:%G:%a' "$ENV_FILE")" == root:root:600 ]] || fail "Unsafe environment file."
    ! grep -Ev '^[[:space:]]*(#|$)' "$ENV_FILE" | grep -E 'REPLACE_WITH|URL_ENCODED_PASSWORD|^(DB_WRITE_URL|DB_READ_HOSTS|LARAVEL_CLOUD|SESSION_DOMAIN|SESSION_CONNECTION|DB_QUEUE_CONNECTION|DB_QUEUE_FAILED_CONNECTION|DB_CACHE_CONNECTION|DB_CACHE_LOCK_CONNECTION|APP_BASE_PATH)=' >/dev/null || fail "Replace placeholders and remove routing overrides."
    for pair in APP_ENV=production APP_DEBUG=false DB_CONNECTION=postgres SESSION_DRIVER=database SESSION_ENCRYPT=true SESSION_SECURE_COOKIE=true SESSION_SAME_SITE=lax SESSION_COOKIE=roxi_commander_prod_session CACHE_STORE=database QUEUE_CONNECTION=database ROXI_MANAGED_TRANSPORT_ENABLED=0 ROXI_WEB_TRUSTED_PROXY=192.168.50.47 ROXI_WEB_TRUSTED_HOST=commander.roxivia.ir; do
        grep -Fxq "$pair" "$ENV_FILE" || fail "Required setting missing: ${pair%%=*}"
        [[ "$(grep -c "^${pair%%=*}=" "$ENV_FILE")" == 1 ]] || fail "Duplicate setting: ${pair%%=*}"
    done
    local origin="https://$(sed -n 's/^ROXI_WEB_TRUSTED_HOST=//p' "$ENV_FILE")"
    grep -Fxq "APP_URL=$origin" "$ENV_FILE" || fail "Required setting missing: APP_URL"
    [[ "$(grep -c '^APP_URL=' "$ENV_FILE")" == 1 ]] || fail "Duplicate setting: APP_URL"
    [[ "$(grep -c '^ROXI_PRODUCTION_OPERATIONS_ENABLED=' "$ENV_FILE" || true)" -le 1 ]] || fail "Duplicate production operations policy."
    if grep -Fxq 'ROXI_PRODUCTION_OPERATIONS_ENABLED=true' "$ENV_FILE"; then
        grep -Fxq 'ROXI_WEB_LOCAL_AUTH=true' "$ENV_FILE" || fail "Production MCP requires local authentication."
        for pair in MCP_HTTP=true MCP_ALLOW_WRITES=true MCP_PATH=/mcp "MCP_AUTHORIZATION_SERVERS=$origin" "ROXI_MCP_OAUTH_ISSUER=$origin" "ROXI_MCP_OAUTH_RESOURCE=${origin}/api/mcp/projects"; do
            grep -Fxq "$pair" "$ENV_FILE" || fail "Required MCP setting missing: ${pair%%=*}"
            [[ "$(grep -c "^${pair%%=*}=" "$ENV_FILE")" == 1 ]] || fail "Duplicate MCP setting: ${pair%%=*}"
        done
        ! grep -Eq '^MCP_TOKENS?=.+' "$ENV_FILE" || fail "Static MCP tokens are forbidden when OAuth is enabled."
    else
        for pair in MCP_HTTP=false MCP_ALLOW_WRITES=false; do
            grep -Fxq "$pair" "$ENV_FILE" || fail "Required setting missing: ${pair%%=*}"
            [[ "$(grep -c "^${pair%%=*}=" "$ENV_FILE")" == 1 ]] || fail "Duplicate setting: ${pair%%=*}"
        done
    fi
    [[ "$(grep -c '^APP_KEY=' "$ENV_FILE")" == 1 && "$(grep -c '^DATABASE_URL=' "$ENV_FILE")" == 1 ]] || fail "Duplicate or missing key/DB URL."
    local key url
    key="$(sed -n 's/^APP_KEY=base64://p' "$ENV_FILE")"
    [[ "$key" =~ ^[A-Za-z0-9+/=]+$ && "$(printf '%s' "$key" | base64 -d | wc -c)" == 32 ]] || fail "Invalid APP_KEY."
    url="$(sed -n 's/^DATABASE_URL=//p' "$ENV_FILE")"
    [[ "$url" =~ ^postgres://roxi_commander_web:[A-Za-z0-9%._~-]+@127\.0\.0\.1:5432/roxi_remote_commander$ ]] || fail "Use the dedicated production PostgreSQL role and database (verify the DB name first)."
    [[ "$(grep -c '^MAIL_MAILER=' "$ENV_FILE")" == 1 ]] || fail "Missing or duplicate MAIL_MAILER."
    [[ "$(grep -c '^ROXI_WEB_INVITE_ONLY=' "$ENV_FILE")" == 1 ]] || fail "Missing or duplicate registration policy."
    grep -Eq '^ROXI_WEB_INVITE_ONLY=(true|false)$' "$ENV_FILE" || fail "Invalid registration policy."
    [[ "$(grep -c '^ROXI_GOOGLE_ONLY=' "$ENV_FILE" || true)" == 1 ]] || fail "Missing or duplicate Google-only policy."
    grep -Eq '^ROXI_GOOGLE_ONLY=(true|false)$' "$ENV_FILE" || fail "Invalid Google-only policy."
    [[ "$(grep -c '^ROXI_WEB_LOCAL_AUTH=' "$ENV_FILE" || true)" -le 1 ]] || fail "Duplicate local authentication policy."
    if grep -Fxq 'ROXI_WEB_LOCAL_AUTH=true' "$ENV_FILE"; then
        grep -Fxq 'ROXI_GOOGLE_ONLY=false' "$ENV_FILE" || fail "Local authentication conflicts with Google-only."
        grep -Fxq 'MAIL_MAILER=log' "$ENV_FILE" || fail "Local authentication requires no email delivery."
    elif grep -Fxq 'ROXI_GOOGLE_ONLY=true' "$ENV_FILE"; then
        grep -Fxq 'ROXI_WEB_INVITE_ONLY=true' "$ENV_FILE" || fail "Google-only requires invite-only."

        [[ "$(grep -c '^ROXI_GOOGLE_ONLY=' "$ENV_FILE")" == 1 && "$(grep -c '^GOOGLE_CLIENT_ID=' "$ENV_FILE")" == 1 ]] || fail "Missing or duplicate Google settings."
        grep -Fxq 'MAIL_MAILER=log' "$ENV_FILE" || fail "Google-only mode uses no mail verification."
        grep -Eq '^GOOGLE_CLIENT_ID=[A-Za-z0-9-]+[.]apps[.]googleusercontent[.]com$' "$ENV_FILE" || fail "Configure a valid Google web client ID."
    else
        grep -Fxq 'ROXI_WEB_INVITE_ONLY=true' "$ENV_FILE" || fail "Email mode requires invite-only."
        grep -Fxq 'MAIL_MAILER=resend' "$ENV_FILE" || fail "Configure real email or Google-only mode."
        grep -Eq '^RESEND_API_KEY=re_[A-Za-z0-9_-]+$' "$ENV_FILE" || fail "Configure a real Resend key."
        grep -Eq '^MAIL_FROM_ADDRESS=[^[:space:]@]+@[^[:space:]@]+$' "$ENV_FILE" || fail "Configure verified sender."
    fi
}
run_console() {
    local path=$1; shift
    systemd-run --quiet --wait --pipe --collect --property=User=roxi_commander_web --property=Group=roxi_commander_web --property=WorkingDirectory="$path" --property=EnvironmentFile="$ENV_FILE" --property=UMask=0077 "$path/roxi-remote-commander" "$@"
}
migration_status_current() {
    local status
    status="$(run_console "$1" migrate:status)" || return 1
    printf '%s\n' "$status"
    alpha_migration_status_current <<< "$status"
}
release_ready() {
    local path=$1 name
    name="${path##*/}"
    [[ "$path" == "$BASE/releases/$name" && "$name" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]{0,79}$ ]] || return 1
    [[ -d "$path" && ! -L "$path" && -x "$path/roxi-remote-commander" ]] || return 1
    (cd "$path" && sha256sum --strict -c SHA256SUMS >/dev/null) || return 1
    [[ "$(readlink "$path/storage")" == "$STATE/storage" ]] || return 1
    if grep -Fxq 'ROXI_GOOGLE_ONLY=true' "$ENV_FILE"; then
        run_console "$path" roxi:google-login-ready || return 1
    fi
    if grep -Fxq 'ROXI_WEB_LOCAL_AUTH=true' "$ENV_FILE"; then
        run_console "$path" roxi:local-login-ready || return 1
    fi
    if grep -Fxq 'ROXI_WEB_ENROLLMENT_ENABLED=true' "$ENV_FILE"; then
        run_console "$path" roxi:enrollment-bootstrap-ready || return 1
    fi
    if grep -Fxq 'ROXI_PRODUCTION_OPERATIONS_ENABLED=true' "$ENV_FILE"; then
        run_console "$path" roxi:mcp:ready || return 1
    fi
    migration_status_current "$path"
}
health() {
    local tries=0
    until curl --noproxy '*' -fsS --connect-timeout 2 --max-time 4 -H 'Host: commander.roxivia.ir' http://192.168.50.73:18743/up >/dev/null; do
        ((++tries < 15)) || return 1
        sleep 1
    done
    systemctl is-active --quiet "${UNITS[0]}" && systemctl is-active --quiet "${UNITS[1]}" && systemctl is-active --quiet "${UNITS[2]}"
}
switch_to() {
    ln -s "$1" "$BASE/.current-new"
    mv -Tf "$BASE/.current-new" "$BASE/current"
}
case "$mode" in
    prepare)
        [[ $# -eq 0 ]] || fail "prepare takes no arguments"
        prepare
        echo "Prepared units and environment template only. No service activated."
        ;;
    stage)
        [[ $# -eq 2 ]] || fail "stage RELEASE ARTIFACT_DIR"
        valid_release "$1"
        artifact="$(realpath "$2")"
        "$ROOT/deploy/scripts/verify-alpha-web-artifact.sh" "$artifact"
        prepare
        dest="$BASE/releases/$1"
        [[ ! -e "$dest" ]] || fail "Release already exists."
        tmp="$(mktemp -d "$BASE/releases/.stage.XXXXXX")"
        trap 'rm -rf -- "$tmp"' EXIT
        install -m 0755 "$artifact/roxi-remote-commander" "$tmp/roxi-remote-commander"
        cp -R "$artifact/public" "$artifact/resources" "$tmp/"
        cp "$artifact/SHA256SUMS" "$tmp/"
        find "$tmp" -type d -exec chmod 0755 {} +
        find "$tmp/public" "$tmp/resources" -type f -exec chmod 0644 {} +
        chmod 0644 "$tmp/SHA256SUMS"
        chown -R root:root "$tmp"
        "$ROOT/deploy/scripts/verify-alpha-web-artifact.sh" "$tmp"
        ln -s "$STATE/storage" "$tmp/storage"
        mv "$tmp" "$dest"
        trap - EXIT
        echo "Staged $1 without switching the active release."
        ;;
    migrate)
        [[ $# -eq 1 ]] || fail "migrate RELEASE"
        valid_release "$1"
        assert_env
        dest="$BASE/releases/$1"
        [[ -x "$dest/roxi-remote-commander" && ! -L "$dest" ]] || fail "Release not staged."
        (cd "$dest" && sha256sum --strict -c SHA256SUMS >/dev/null)
        [[ "$(readlink "$dest/storage")" == "$STATE/storage" ]] || fail "Invalid state path."
        # Use the separate schema owner through the reviewed local PostgreSQL socket.
        # The application runtime role never receives DDL privileges.
        backup_dir="$CONFIG/backups"
        [[ ! -L "$backup_dir" ]] || fail "Unsafe backup directory."
        install -d -o root -g root -m 0700 "$backup_dir"
        backup="$(mktemp "$backup_dir/before-$1.XXXXXX.dump")"
        if ! runuser -u postgres -- pg_dump -h /var/run/postgresql -p 5432 -Fc roxi_remote_commander > "$backup"; then
            fail "Backup failed; no migration executed. Inspect $backup."
        fi
        pg_restore -l "$backup" >/dev/null || fail "Backup archive could not be read; no migration executed."
        echo "Database backup: $backup"
        systemd-run --quiet --wait --pipe --collect \
            -p User=postgres -p "WorkingDirectory=$dest" -p "EnvironmentFile=$ENV_FILE" -p UMask=0077 \
            /usr/bin/env 'DATABASE_URL=postgres://postgres@localhost:5432/roxi_remote_commander?host=%2Fvar%2Frun%2Fpostgresql' \
            "$dest/roxi-remote-commander" migrate --force
        migration_status_current "$dest" || fail "Migration status is not current."
        echo "Migration complete; active release unchanged."
        ;;
    activate)
        [[ $# -eq 1 ]] || fail "activate RELEASE (also used for rollback)"
        valid_release "$1"
        assert_env
        dest="$BASE/releases/$1"
        [[ -x "$dest/roxi-remote-commander" && ! -L "$dest" ]] || fail "Release not staged."
        (cd "$dest" && sha256sum --strict -c SHA256SUMS >/dev/null)
        [[ "$(readlink "$dest/storage")" == "$STATE/storage" ]] || fail "Invalid state path."
        [[ ! -e "$BASE/.current-new" && ! -L "$BASE/.current-new" ]] || fail "Stale release switch; inspect manually."
        if [[ -e "$BASE/current" && ! -L "$BASE/current" ]]; then fail "Current must be a symlink."; fi
        old="$(readlink "$BASE/current" || true)"
        release_ready "$dest" || fail "Release compatibility or migration status is not current. DBA must review."
        systemctl start roxi-alpha-web-firewall.service
        nft list table inet roxi_alpha_web >/dev/null
        systemctl stop "${UNITS[@]}"
        switch_to "$dest"
        if systemctl start "${UNITS[@]}" && health; then
            systemctl enable "${UNITS[@]}" roxi-alpha-web-firewall.service
            echo "Activated $1; local health and three services passed."
        else
            systemctl stop "${UNITS[@]}" || fail "Failed release could not be stopped; no rollback switch attempted. Inspect Alpha units."
            if [[ -n "$old" && -x "$old/roxi-remote-commander" ]]; then
                # Health failure does not authorize an incompatible downgrade.
                # Recheck the old artifact, current config and live schema.
                release_ready "$old" || fail "Automatic rollback refused: prior release is incompatible; Alpha units remain stopped. DBA must review."
                switch_to "$old"
                systemctl start "${UNITS[@]}" && health || {
                    systemctl stop "${UNITS[@]}" || fail "Rollback health and service stop failed; inspect Alpha units immediately."
                    fail "Rollback health failed; Alpha units remain stopped. Inspect services."
                }
            else
                rm -f "$BASE/current"
            fi
            fail "Activation failed; prior release restored where available."
        fi
        ;;
    console)
        [[ $# -ge 1 ]] || fail "console COMMAND"
        assert_env
        [[ -L "$BASE/current" && -x "$BASE/current/roxi-remote-commander" ]] || fail "No active release."
        case "$1" in
            roxi:user:create|roxi:user:approve-local|roxi:user:verify|roxi:user:admin|roxi:quota:set|roxi:mcp:admit-owner|roxi:mcp:client:register|roxi:mcp:client:remove)
                [[ $# -eq 1 && -t 0 && -t 1 ]] || fail "Interactive terminal required."
                exec systemd-run --quiet --wait --pty --collect --property=User=roxi_commander_web --property=Group=roxi_commander_web --property=WorkingDirectory="$BASE/current" --property=EnvironmentFile="$ENV_FILE" --property=UMask=0077 "$BASE/current/roxi-remote-commander" "$@"
                ;;
            migrate:status|roxi:queue-probe|queue:failed|schedule:list|roxi:mcp:ready) run_console "$BASE/current" "$@" ;;
            *) fail "Command is not in the operator allowlist." ;;
        esac
        ;;
    *) fail "Unknown action." ;;
esac
