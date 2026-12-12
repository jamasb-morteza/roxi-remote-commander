#!/usr/bin/env bash
# Real native release binary comparison in a private PostgreSQL cluster.
# Pass the trusted historical artifact directory. No production config/DB
# or installed release is modified. No root or external network needed.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ $(id -u) != 0 && $# == 1 && -d "$1" && ! -L "$1" ]]
artifact="$(realpath "$1")"
[[ -f "$artifact/SHA256SUMS" && -f "$artifact/roxi-remote-commander" && ! -L "$artifact/roxi-remote-commander" ]]
(cd "$artifact" && sha256sum --strict -c SHA256SUMS >/dev/null)
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]]
umask 077
tmp="$(mktemp -d /tmp/roxi-hub-schema.XXXXXXXX)"
name="roxi-hub-schema-$(basename "$tmp" | cut -d. -f2 | tr '[:upper:]' '[:lower:]')"
image="localhost/$name:fixture"
relay=
cleanup() {
    local rc=$?
    podman rm -f "$name-cli" >/dev/null 2>&1 || true
    podman secret rm "$name-env" >/dev/null 2>&1 || true
    podman image rm "$image" >/dev/null 2>&1 || true
    if [[ -n "$relay" ]]; then kill "$relay" 2>/dev/null || true; wait "$relay" 2>/dev/null || true; fi
    "$bin/pg_ctl" -D "$tmp/db" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
    return "$rc"
}
trap cleanup EXIT
source deploy/scripts/alpha-migration-status.sh
# Pure parser controls, including a migration NAME with "pending".
printf 'Migration Batch Status\n2026_12_11_020000_add_pending_process_intents 1 ran\n' | alpha_migration_status_current
for status in 'pending' 'pending, out of order' 'ran, not registered' ''; do
    if printf 'Migration Batch Status\n2026_12_11_020000_add_pending_process_intents 1 %s\n' "$status" | alpha_migration_status_current; then
        echo 'Unexpected parser acceptance'; exit 1
    fi
done
if printf 'No migrations found.\n' | alpha_migration_status_current; then exit 1; fi
cargo build --offline --locked --features mcp-for-laravel-rust --bin roxi-remote-commander -j2
current="$(realpath target/debug/roxi-remote-commander)"
[[ "$(sha256sum "$current" | cut -d' ' -f1)" != "$(sha256sum "$artifact/roxi-remote-commander" | cut -d' ' -f1)" ]]
mkdir -p "$tmp/rootfs/bin" "$tmp/rootfs/private" "$tmp/rootfs/links" "$tmp/rootfs/stage" "$tmp/socket" "$tmp/links"
chmod 755 "$tmp/links"
install -m755 "$artifact/roxi-remote-commander" "$tmp/rootfs/bin/previous-hub"
install -m755 "$current" "$tmp/rootfs/bin/current-hub"
install -m755 /usr/bin/busybox "$tmp/rootfs/bin/busybox"
install -m755 /usr/bin/socat "$tmp/rootfs/bin/socat"
for tool in sh sleep; do ln -s busybox "$tmp/rootfs/bin/$tool"; done
for file in "$current" "$artifact/roxi-remote-commander" /usr/bin/busybox /usr/bin/socat; do
    while IFS= read -r lib; do cp -L --parents "$lib" "$tmp/rootfs/"; done < <(ldd "$file" | awk '{for(i=1;i<=NF;i++) if($i ~ /^\//) print $i}')
done
mkdir -p "$tmp/rootfs/usr/share"
cp -a /usr/share/zoneinfo "$tmp/rootfs/usr/share/"
touch "$tmp/rootfs/private/fixture.env"
chmod -R a+rX "$tmp/rootfs"
printf 'FROM scratch\nCOPY rootfs /\n' > "$tmp/Containerfile"
# Exclude DB/secret staging paths from the build context by using a subdir.
mkdir "$tmp/context"
mv "$tmp/rootfs" "$tmp/Containerfile" "$tmp/context/"
podman build --network=none --pull=never --layers=false -t "$image" "$tmp/context" >/dev/null
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/db" -U roxi_stage_admin --auth-local=trust --auth-host=scram-sha-256 --encoding=UTF8 --no-locale >/dev/null
"$bin/pg_ctl" -D "$tmp/db" -l "$tmp/pg.log" -o "-k $tmp/socket -p 55443 -c listen_addresses=127.0.0.1 -c shared_buffers=16MB -c max_connections=12" -w start >/dev/null
base=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 55443 -U roxi_stage_admin)
password=$(openssl rand -hex 24)
"${base[@]}" -d postgres -q <<SQL
CREATE ROLE roxi_test LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS PASSWORD '$password';
CREATE DATABASE roxi_remote_commander_testing OWNER roxi_test;
REVOKE CONNECT,TEMP ON DATABASE roxi_remote_commander_testing FROM PUBLIC;
SQL
# The previous binary's original test DB guard remains unchanged:
# its loopback 16432 belongs exclusively to this isolated namespace.
socat "UNIX-LISTEN:$tmp/links/db.sock,mode=0666,fork" TCP4:127.0.0.1:55443 >"$tmp/relay.log" 2>&1 &
relay=$!
for _ in {1..100}; do [[ -S "$tmp/links/db.sock" ]] && break; sleep .1; done
[[ -S "$tmp/links/db.sock" ]]
cat > "$tmp/fixture.env" <<ENV
APP_ENV=testing
APP_DEBUG=false
APP_KEY=base64:$(openssl rand -base64 32)
APP_URL=https://127.0.0.1
DB_CONNECTION=postgres
DATABASE_URL=postgres://roxi_test:$password@127.0.0.1:16432/roxi_remote_commander_testing
MCP_HTTP=false
MCP_ALLOW_WRITES=false
ROXI_MANAGED_TRANSPORT_ENABLED=0
ROXI_WEB_LOCAL_AUTH=true
SESSION_DRIVER=memory
CACHE_STORE=memory
QUEUE_CONNECTION=database
ENV
podman secret create "$name-env" "$tmp/fixture.env" >/dev/null
run_hub() {
    local release=$1; shift
    [[ "$release" == previous-hub || "$release" == current-hub ]]
    podman run --rm --name "$name-cli" --pull=never --network=none --userns=auto:size=1024 --user 100:100 \
      --pid=private --ipc=private --cap-drop=ALL --security-opt=no-new-privileges \
      --read-only --read-only-tmpfs=false --memory=384m --memory-swap=384m --cpus=1 --pids-limit=96 \
      --unsetenv-all --http-proxy=false --env PATH=/bin --env HOME=/stage --env LANG=C.UTF-8 --workdir /stage \
      --volume "$tmp/links:/links:ro" --secret "$name-env,target=/private/fixture.env,uid=100,gid=100,mode=0400" \
      "$image" /bin/sh -ec '
        /bin/socat TCP4-LISTEN:16432,bind=127.0.0.1,reuseaddr,fork UNIX-CONNECT:/links/db.sock &
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            if /bin/socat -u OPEN:/dev/null TCP4:127.0.0.1:16432,connect-timeout=1 2>/dev/null; then break; fi
            sleep .1
        done
        set -a; . /private/fixture.env; set +a
        release="$1"; shift; exec "/bin/$release" "$@"
      ' sh "$release" "$@"
}
db=roxi_remote_commander_testing
run_hub previous-hub migrate --force
run_hub previous-hub migrate:status > "$tmp/old-status"
alpha_migration_status_current < "$tmp/old-status"
echo 'PASS: original installed release on its own actual schema'
run_hub current-hub migrate:status > "$tmp/pending-status"
grep -E 'pending' "$tmp/pending-status" >/dev/null
if alpha_migration_status_current < "$tmp/pending-status"; then exit 1; fi
echo 'PASS: current native Hub cannot activate before forward migrations'
run_hub current-hub migrate --force
run_hub current-hub migrate:status > "$tmp/current-status"
cat "$tmp/current-status"
alpha_migration_status_current < "$tmp/current-status"
before=$("${base[@]}" -d "$db" -Atq -c "SELECT md5(string_agg(to_jsonb(m)::text,E'\\n' ORDER BY migration)) FROM migrations m")
run_hub previous-hub migrate:status > "$tmp/old-on-new"
grep -E 'ran, not registered' "$tmp/old-on-new" | tail -5
grep -E '2026_12_11_100000_extend_executable_process_contract.*ran, not registered' "$tmp/old-on-new" >/dev/null
if alpha_migration_status_current < "$tmp/old-on-new"; then exit 1; fi
[[ "$("${base[@]}" -d "$db" -Atq -c "SELECT md5(string_agg(to_jsonb(m)::text,E'\\n' ORDER BY migration)) FROM migrations m")" == "$before" ]]
run_hub current-hub migrate:status > "$tmp/returned-status"
alpha_migration_status_current < "$tmp/returned-status"
echo 'PASS: historical native Hub refused against upgraded schema; current release accepted, exact migration history retained'
