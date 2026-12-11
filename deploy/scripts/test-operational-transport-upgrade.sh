#!/usr/bin/env bash
# Private PostgreSQL 18 cluster. No existing database, service or credentials.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ $(id -u) != 0 ]] || { echo 'Run unprivileged'; exit 2; }
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]] || { echo 'PostgreSQL 18 required'; exit 2; }
umask 077
tmp="$(mktemp -d /tmp/roxi-operational-qa.XXXXXXXX)"
cleanup() {
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
}
trap cleanup EXIT
mkdir "$tmp/socket"
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/data" -U roxi_qa_owner --auth=trust --encoding=UTF8 --no-locale >/dev/null
"$bin/pg_ctl" -D "$tmp/data" -l "$tmp/postgres.log" -o "-k $tmp/socket -p 55439 -c listen_addresses='' -c shared_buffers=16MB -c max_connections=12" -w start >/dev/null
db=roxi_remote_commander_operational_qa
base=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 55439 -U roxi_qa_owner)
"${base[@]}" -d postgres -c "CREATE DATABASE $db" >/dev/null
qa=("${base[@]}" -d "$db")
# Use exact static domain migration SQL, not a separately maintained job schema.
# Framework/provider tables below are minimal matching fixtures, not a test of
# the framework's migration runner or the provider's full schema.
python3 - "$tmp" <<'PY'
from pathlib import Path
import re,sys
def ddl(p):
    s=p.read_text()
    m=re.findall(r'db::query!\(tx,\s*(?:r#"([\s\S]*?)"#|"((?:[^"\\]|\\.)*)")\)\.unprepared\(\)',s)
    assert len(m)==1 and s.count('db::query!')==1,p
    raw,normal=m[0]
    def decode(m):
        return {'\\':'\\','"':'"','n':'\n','r':'\r','t':'\t'}[m.group(1)]
    return (raw or re.sub(r'\\(.)',decode,normal)).replace('{{','{').replace('}}','}')
tmp=Path(sys.argv[1])
paths=sorted(Path('database/migrations').glob('2026*.rs'))
cut=next(i for i,p in enumerate(paths) if p.name.startswith('2026_12_10_070000'))
base_schema="""CREATE TABLE users(id bigint PRIMARY KEY,email_verified_at timestamptz,password text NOT NULL DEFAULT 'fixture-secret');
CREATE TABLE migrations(id bigint PRIMARY KEY);
"""
(tmp/'before.sql').write_text(base_schema+'\n'.join(map(ddl,paths[:cut])))
(tmp/'upgrade.sql').write_text('BEGIN;\n'+'\n'.join(map(ddl,paths[cut:]))+'\nCOMMIT;\n')
provider="""CREATE TABLE oauth_clients(id bigint PRIMARY KEY,kind text NOT NULL,secret_hash text);
CREATE TABLE api_tokens(id bigint PRIMARY KEY,holder_type text NOT NULL,holder_id bigint NOT NULL,resource text,expires_at timestamptz,abilities jsonb,secret_hash text);
CREATE TABLE oauth_grants(id bigint PRIMARY KEY,oauth_client_id bigint REFERENCES oauth_clients(id),holder_type text NOT NULL,holder_id bigint NOT NULL,resource text,scopes jsonb,api_token_id bigint,expires_at timestamptz);
CREATE TABLE oauth_authorization_codes(id bigint PRIMARY KEY,code_hash text);
CREATE TABLE oauth_refresh_tokens(id bigint PRIMARY KEY,token_hash text);
"""
(tmp/'oauth.sql').write_text(provider+'\n'.join(map(ddl,sorted(Path('database/local_mcp_oauth_migrations').glob('*.rs')))))
# Compile the actual SELECT and UPDATE shapes from runtime actions against
# the restricted role with EXPLAIN (no mutation). Every dynamic parameter is
# typed explicitly; a new unknown parameter or SQL construct fails the test.
queries=[]
sources=['managed_read','managed_mutation','managed_process','read_lease']
for name in sources:
    s=Path(f'src/domains/jobs/actions/{name}.rs').read_text()
    for sql in re.findall(r'db::query!\(\s*(?:tx,\s*)?"((?:[^"\\]|\\.)*)"',s):
        if name=='read_lease' and ('token_digest=' in sql or 'WITH expired AS' in sql): continue
        if not sql.lstrip().startswith(('SELECT','UPDATE','INSERT')): continue
        queries.append((name,sql))
s=Path('src/domains/identity/actions/local_mcp.rs').read_text()
section=s[s.index('pub async fn verify_process_origin'):s.index('pub async fn authenticate')]
queries.extend(('oauth_origin',q) for q in re.findall(r'db::query!\(\s*tx,\s*"((?:[^"\\]|\\.)*)"',section))
params={k:"'10000000-0000-4000-8000-000000000001'" for k in ['id','job_id','org','device','profile','session','dispatch','dispatch_id']}
params.update({k:'false' for k in ['stderr','recovery','success','cancellation','listing_enabled']})
params.update({k:"'fixture'" for k in ['peer','event','state','digest','resource','data']})
params.update(generation='1',body="'{}'",actor='1')
out=['SET ROLE roxi_operational_transport;']
for name,q in queries:
    q=re.sub(r'\{([a-zA-Z_][a-zA-Z_0-9]*)\}',lambda m:params[m[1]],q)
    out+=['-- '+name,'EXPLAIN (COSTS OFF) '+q+';']
assert len(queries)>25,len(queries)
out+=['RESET ROLE;',f"SELECT 'PASS: {len(queries)} actual managed SQL shapes planned as restricted role';"]
(tmp/'queries.sql').write_text('\n'.join(out))
PY
"${qa[@]}" -f "$tmp/before.sql" >/dev/null
"${qa[@]}" -f tests/fixtures/managed-read-upgrade-before.sql >/dev/null
# Snapshot after read-lane migration: later migration must preserve every
# pre-existing column and row, including historical receipt and audit.
"${qa[@]}" -c 'CREATE TABLE qa_prior_jobs AS SELECT to_jsonb(j) AS body FROM remote_job_intents j; CREATE TABLE qa_prior_events AS SELECT to_jsonb(e) AS body FROM remote_job_intent_events e;' >/dev/null
# Inject an error immediately before COMMIT to verify atomicity of this
# grouped SQL rehearsal; the application migration runner is a separate gate.
sed 's/^COMMIT;$/SELECT 1\/0; COMMIT;/' "$tmp/upgrade.sql" >"$tmp/failing-upgrade.sql"
if "${qa[@]}" -f "$tmp/failing-upgrade.sql" >"$tmp/migration-failure.log" 2>&1; then
    echo 'Injected migration failure did not fail' >&2; exit 1
fi
grep -q 'division by zero' "$tmp/migration-failure.log"
[[ "$("${qa[@]}" -Atq -c "SELECT NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid='public.remote_job_intents'::regclass AND attname IN ('process_managed','mutation_managed') AND NOT attisdropped) AND NOT EXISTS(SELECT 1 FROM qa_prior_jobs s WHERE NOT EXISTS(SELECT 1 FROM remote_job_intents j WHERE to_jsonb(j)=s.body))")" == t ]]
echo 'PASS: injected grouped migration failure rolls back DDL and preserves legacy rows'
"$bin/pg_dump" -h "$tmp/socket" -p 55439 -U roxi_qa_owner -Fc -f "$tmp/pre-upgrade.dump" "$db"
"${qa[@]}" -f "$tmp/upgrade.sql" >/dev/null
"${qa[@]}" -f "$tmp/oauth.sql" >/dev/null
"${qa[@]}" <<'SQL' >/dev/null
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
CREATE ROLE roxi_operational_transport NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS;
CREATE ROLE roxi_transport NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS;
GRANT USAGE ON SCHEMA public TO roxi_transport;
GRANT SELECT ON users,organization_memberships,agent_profiles,devices,device_certificate_pins,device_credentials,device_sessions TO roxi_transport;
GRANT UPDATE ON devices,device_certificate_pins,device_credentials,device_sessions TO roxi_transport;
SQL
"${qa[@]}" -v dbname="$db" -f deploy/sql/managed-transport-row-lock-grants.sql >/dev/null
# An unexpected sensitive grant must make the whole grant transaction fail.
"${qa[@]}" -c 'GRANT SELECT (secret_hash) ON api_tokens TO roxi_operational_transport' >/dev/null
if "${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >"$tmp/drift.log" 2>&1; then
    echo 'Unexpected sensitive privilege was accepted' >&2; exit 1
fi
grep -q 'Unexpected effective privilege on api_tokens.secret_hash' "$tmp/drift.log"
[[ "$("${qa[@]}" -Atq -c "SELECT NOT has_any_column_privilege('roxi_operational_transport','remote_job_intents','SELECT,UPDATE') AND NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid='api_tokens'::regclass AND attname='roxi_operational_lock_guard' AND NOT attisdropped)")" == t ]]
"${qa[@]}" -c 'REVOKE SELECT (secret_hash) ON api_tokens FROM roxi_operational_transport' >/dev/null
echo 'PASS: privilege drift fails atomically (no new grants or guard DDL)'
"${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >/dev/null
"${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >/dev/null
"${qa[@]}" -f "$tmp/queries.sql" | tail -6
"${qa[@]}" -f tests/fixtures/operational-transport-upgrade.sql
# Real independent database sessions: live-origin FOR SHARE must serialize
# with revocation; once the revoker commits no live origin remains.
cat >"$tmp/live-origin.sql" <<'SQL'
SELECT t.id FROM remote_job_intents j
JOIN mcp_local_account_bindings b ON b.id=j.process_oauth_binding_id AND b.actor_id=j.actor_id AND b.organization_id=j.organization_id
JOIN oauth_grants g ON g.id=j.process_oauth_grant_id AND g.holder_id=j.actor_id
JOIN api_tokens t ON t.id=g.api_token_id AND t.holder_id=j.actor_id
JOIN oauth_clients c ON c.id=g.oauth_client_id
JOIN users u ON u.id=j.actor_id
JOIN organization_memberships m ON m.organization_id=j.organization_id AND m.user_id=j.actor_id
WHERE j.id='30000000-0000-4000-8000-000000000003'
 AND b.can_submit AND b.can_request_process AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL
 AND c.kind='public' AND g.holder_type='user' AND t.holder_type='user'
 AND g.resource='https://qa.invalid/api/mcp/projects' AND t.resource='https://qa.invalid/api/mcp/projects'
 AND g.expires_at>clock_timestamp() AND t.expires_at>clock_timestamp()
 AND g.scopes @> '["process.request"]' AND t.abilities @> '["projects.read","process.request"]'
FOR SHARE OF g,t,c,b,m,u;
SQL
{
    echo 'BEGIN; SET LOCAL ROLE roxi_operational_transport;'
    cat "$tmp/live-origin.sql"
    echo 'SELECT pg_sleep(2); COMMIT;'
} >"$tmp/hold.sql"
PGAPPNAME=roxi_operational_hold "${qa[@]}" -Atq -f "$tmp/hold.sql" >"$tmp/hold.log" & holder=$!
wait_event() {
    local app=$1 event=$2
    for _ in {1..80}; do
        if [[ "$("${qa[@]}" -Atq -c "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE application_name='$app' AND $event)")" == t ]]; then return 0; fi
        sleep .03
    done
    echo "Expected lock event missing: $app" >&2; return 1
}
wait_event roxi_operational_hold "wait_event='PgSleep'"
PGAPPNAME=roxi_operational_revoke "${qa[@]}" -q -c "DELETE FROM oauth_grants WHERE id=1" >"$tmp/revoke.log" & revoker=$!
wait_event roxi_operational_revoke "wait_event_type='Lock'"
wait "$holder"; wait "$revoker"
grep -Fxq 1 "$tmp/hold.log"
[[ -z "$( { echo 'SET ROLE roxi_operational_transport;'; cat "$tmp/live-origin.sql"; } | "${qa[@]}" -Atq)" ]]
echo 'PASS: independent OAuth revocation waits for authority lock; next check rejects revoked grant'

"${qa[@]}" -f deploy/sql/operational-transport-qa-revoke.sql >/dev/null
"${qa[@]}" -f tests/fixtures/operational-transport-rollback.sql
"${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >/dev/null
"${qa[@]}" -f "$tmp/queries.sql" | tail -6
# Verify the pre-upgrade backup actually restores into a separate database;
# never overwrite the database containing accepted operational history.
"${base[@]}" -d postgres -c 'CREATE DATABASE roxi_operational_restore_qa' >/dev/null
"$bin/pg_restore" -h "$tmp/socket" -p 55439 -U roxi_qa_owner -d roxi_operational_restore_qa --exit-on-error "$tmp/pre-upgrade.dump"
[[ "$("${base[@]}" -d roxi_operational_restore_qa -Atq -c "SELECT (SELECT count(*) FROM remote_job_intents)=6 AND NOT EXISTS(SELECT 1 FROM qa_prior_jobs s WHERE NOT EXISTS(SELECT 1 FROM remote_job_intents j WHERE to_jsonb(j)=s.body)) AND NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid='remote_job_intents'::regclass AND attname='process_managed' AND NOT attisdropped)")" == t ]]
echo 'PASS: pre-upgrade archive restored into separate database; six historical jobs verified'
echo 'PASS: grant/revoke/regrant, additive schema, legacy history and runtime SQL'
