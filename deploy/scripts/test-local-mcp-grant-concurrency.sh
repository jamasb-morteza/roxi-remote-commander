#!/usr/bin/env bash
# PostgreSQL concurrency acceptance for the isolated first-party grant fence.
# Minimal provider table shape, real versioned Roxi migration, no live database.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ "$(id -u)" != 0 ]] || { echo 'Run as an unprivileged developer'; exit 2; }
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]] || { echo 'PostgreSQL 18 required'; exit 2; }
umask 077
tmp="$(mktemp -d /tmp/roxi-local-grant-qa.XXXXXXXX)"
cleanup() {
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
}
trap cleanup EXIT
mkdir "$tmp/socket"
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/data" -U roxi_qa_owner --auth=trust --no-locale >/dev/null
"$bin/pg_ctl" -D "$tmp/data" -l "$tmp/postgres.log" -o "-k $tmp/socket -p 5432 -c listen_addresses='' -c shared_buffers=16MB -c max_connections=10 -c statement_timeout=10000" -w start >/dev/null
qa=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 5432 -U roxi_qa_owner -d postgres)
python3 - "$tmp" <<'PY'
from pathlib import Path
import re,sys
root=Path('database/local_mcp_oauth_migrations')
names=['2026_12_10_050000_create_mcp_local_account_bindings.rs','2026_12_10_060000_fence_local_mcp_grant_admission.rs']
ddl=[]
for name in names:
    matches=re.findall(r'db::query!\(tx,\s*"([^"\\]*)"\)\.unprepared\(\)',(root/name).read_text())
    assert len(matches)==1,name
    ddl.extend(matches)
schema="""
CREATE TABLE users(id bigint PRIMARY KEY);
CREATE TABLE organizations(id uuid PRIMARY KEY);
CREATE TABLE organization_memberships(organization_id uuid,user_id bigint,PRIMARY KEY(organization_id,user_id));
CREATE TABLE oauth_grants(id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,holder_type varchar(32) NOT NULL,holder_id bigint NOT NULL,expires_at timestamptz NOT NULL);
"""
(Path(sys.argv[1])/'schema.sql').write_text(schema+'\n'.join(ddl))
PY
"${qa[@]}" -f "$tmp/schema.sql" >/dev/null
"${qa[@]}" <<'SQL' >/dev/null
INSERT INTO users VALUES(1),(2);
INSERT INTO organizations VALUES('10000000-0000-4000-8000-000000000001');
INSERT INTO organization_memberships VALUES('10000000-0000-4000-8000-000000000001',1),('10000000-0000-4000-8000-000000000001',2);
INSERT INTO mcp_local_account_bindings(actor_id,organization_id,can_submit) VALUES
 (1,'10000000-0000-4000-8000-000000000001',true),(2,'10000000-0000-4000-8000-000000000001',true);
INSERT INTO oauth_grants(holder_type,holder_id,expires_at)
SELECT 'user',1,now()+interval '1 hour' FROM generate_series(1,4);
SQL
cat > "$tmp/issue.sql" <<'SQL'
BEGIN;
INSERT INTO oauth_grants(holder_type,holder_id,expires_at) VALUES('user',:actor,clock_timestamp()+interval '1 hour');
SELECT pg_sleep(:hold);
\if :rollback
ROLLBACK;
\else
COMMIT;
\endif
SQL
issue() {
    local name="$1" actor="$2" hold="$3" rollback="$4"
    PGAPPNAME="$name" "${qa[@]}" -q -v actor="$actor" -v hold="$hold" -v rollback="$rollback" -f "$tmp/issue.sql"
}
wait_for_event() {
    local name="$1" predicate="$2"
    for _ in {1..80}; do
        if [[ "$("${qa[@]}" -Atq -c "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE application_name='$name' AND $predicate)")" == t ]]; then return 0; fi
        sleep .03
    done
    echo "Expected event missing: $name" >&2; return 1
}
issue local_grant_first 1 3 false >"$tmp/first" 2>&1 & first=$!
wait_for_event local_grant_first "wait_event='PgSleep'"
issue local_grant_second 1 0 false >"$tmp/second" 2>&1 & second=$!
wait_for_event local_grant_second "wait_event_type='Lock'"
issue local_grant_independent 2 0 false >/dev/null
wait_for_event local_grant_first "wait_event='PgSleep'"
wait "$first"
if wait "$second"; then echo 'Concurrent cap violated' >&2; exit 1; fi
grep -q 'Local MCP concurrent grant limit reached' "$tmp/second"
[[ "$("${qa[@]}" -Atq -c 'SELECT count(*) FROM oauth_grants WHERE holder_id=1')" == 5 ]]
# A rolled-back last slot is available to the waiting transaction.
"${qa[@]}" -q -c 'DELETE FROM oauth_grants WHERE id=(SELECT max(id) FROM oauth_grants WHERE holder_id=1)'
issue local_grant_rollback 1 2 true >"$tmp/rollback" 2>&1 & first=$!
wait_for_event local_grant_rollback "wait_event='PgSleep'"
issue local_grant_after 1 0 false >"$tmp/after" 2>&1 & second=$!
wait_for_event local_grant_after "wait_event_type='Lock'"
wait "$first"; wait "$second"
[[ "$("${qa[@]}" -Atq -c 'SELECT count(*) FROM oauth_grants WHERE holder_id=1')" == 5 ]]
# Revoked membership and unsupported transaction snapshots fail closed.
"${qa[@]}" -q -c 'DELETE FROM organization_memberships WHERE user_id=2'
if issue local_grant_revoked 2 0 false >"$tmp/revoked" 2>&1; then echo 'Revoked account admitted' >&2; exit 1; fi
grep -q 'Local MCP account binding unavailable' "$tmp/revoked"
if "${qa[@]}" -q -c "BEGIN ISOLATION LEVEL REPEATABLE READ; INSERT INTO oauth_grants(holder_type,holder_id,expires_at) VALUES('user',1,now()+interval '1 hour'); COMMIT" >"$tmp/isolation" 2>&1; then
    echo 'Unsafe isolation accepted' >&2; exit 1
fi
grep -q 'Local MCP grant admission requires READ COMMITTED' "$tmp/isolation"
echo 'PASS: PostgreSQL grant cap serialized across independent sessions; unrelated account, rollback, revoked binding and isolation verified.'
