#!/usr/bin/env bash
# Independent PostgreSQL sessions; private disposable Unix socket cluster only.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ "$(id -u)" != 0 ]] || { echo 'Run as an unprivileged developer'; exit 1; }
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]] || { echo 'PostgreSQL 18 required'; exit 1; }
tmp="$(mktemp -d /tmp/roxi-quota-qa.XXXXXXXX)"
chmod 700 "$tmp"
cleanup() {
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
}
trap cleanup EXIT
mkdir -m 700 "$tmp/socket"
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/data" -U roxi_qa_owner --auth=trust --no-locale >/dev/null
# Port 5432 here is ONLY a private Unix socket; no TCP listener. This permits
# testing the exact guarded production grant script against disposable data.
"$bin/pg_ctl" -D "$tmp/data" -l "$tmp/postgres.log" -o "-k $tmp/socket -p 5432 -c listen_addresses='' -c shared_buffers=16MB -c max_connections=10 -c statement_timeout=10000" -w start >/dev/null
base=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 5432 -U roxi_qa_owner)
db=roxi_remote_commander
"${base[@]}" -d postgres -c "CREATE DATABASE $db" >/dev/null
qa=("${base[@]}" -d "$db")
# Use the actual versioned DDL (including the quota lock/snapshot functions).
python3 - "$tmp" <<'PY'
from pathlib import Path
import re,sys
root=Path('database/migrations')
names=[
'2026_12_07_210000_create_organizations',
'2026_12_07_210001_create_device_enrollments',
'2026_12_07_213000_create_projects_and_workspaces',
'2026_12_08_010000_create_remote_job_intents',
'2026_12_10_010000_create_request_quota_policies',
]
def ddl(name):
    text=(root/(name+'.rs')).read_text()
    raw=re.findall(r'db::query!\(tx,\s*r#"([\s\S]*?)"#\)\.unprepared\(\)',text)
    quoted=re.findall(r'db::query!\(tx,\s*"([^"\\]*)"\)\.unprepared\(\)',text)
    assert len(raw)+len(quoted)==1,name
    return (raw+quoted)[0].replace('{{','{').replace('}}','}')
(Path(sys.argv[1])/'schema.sql').write_text('CREATE TABLE users(id bigint PRIMARY KEY,email_verified_at timestamptz);\n'+'\n'.join(map(ddl,names)))
PY
"${qa[@]}" -f "$tmp/schema.sql" >/dev/null
"${qa[@]}" <<'SQL' >/dev/null
CREATE ROLE roxi_commander_web NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS;
CREATE ROLE roxi_transport NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS;
GRANT USAGE ON SCHEMA public TO roxi_commander_web, roxi_transport;
GRANT SELECT, INSERT ON remote_job_intents, remote_job_intent_events TO roxi_commander_web;
INSERT INTO users VALUES(1,now()),(2,now());
INSERT INTO organizations(id,name) VALUES('10000000-0000-4000-8000-000000000001','Quota QA');
INSERT INTO organization_memberships(organization_id,user_id,role) VALUES
 ('10000000-0000-4000-8000-000000000001',1,'owner'),('10000000-0000-4000-8000-000000000001',2,'member');
INSERT INTO devices(id,organization_id,display_name,public_key,public_key_fingerprint)
 VALUES('10000000-0000-4000-8000-000000000002','10000000-0000-4000-8000-000000000001','QA',repeat('a',64),repeat('b',64));
INSERT INTO projects(id,organization_id,name)
 VALUES('10000000-0000-4000-8000-000000000003','10000000-0000-4000-8000-000000000001','P'),
       ('10000000-0000-4000-8000-000000000004','10000000-0000-4000-8000-000000000001','Q');
INSERT INTO workspaces(id,organization_id,project_id,name)
 VALUES('10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000003','W'),
       ('10000000-0000-4000-8000-000000000006','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000004','X');
INSERT INTO workspace_device_bindings(id,organization_id,project_id,workspace_id,device_id,requested_root)
 VALUES('10000000-0000-4000-8000-000000000007','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000003','10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000002','/qa/p'),
       ('10000000-0000-4000-8000-000000000008','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000004','10000000-0000-4000-8000-000000000006','10000000-0000-4000-8000-000000000002','/qa/q');
INSERT INTO request_quota_policies(organization_id,actor_id,request_limit)
 VALUES('10000000-0000-4000-8000-000000000001',1,1);
SQL
"${qa[@]}" -v dbname="$db" -f deploy/sql/request-quota-web-grants.sql >/dev/null
# Reject stale-snapshot isolation instead of silently over-admitting.
if "${qa[@]}" -q -c "BEGIN ISOLATION LEVEL REPEATABLE READ; SET LOCAL ROLE roxi_commander_web; SELECT roxi_request_quota_lock('10000000-0000-4000-8000-000000000001',1); COMMIT" >"$tmp/isolation" 2>&1; then
    echo 'Unsafe isolation was accepted' >&2; exit 1
fi
grep -q 'Request quota requires READ COMMITTED isolation' "$tmp/isolation"
# The existing transport role must not acquire quota-policy or function privileges.
[[ "$("${qa[@]}" -Atq -c "SELECT has_function_privilege('roxi_transport','roxi_request_quota_lock(uuid,bigint)','EXECUTE') OR has_function_privilege('roxi_transport','roxi_request_quota_snapshot(uuid,bigint,timestamptz)','EXECUTE') OR has_table_privilege('roxi_transport','request_quota_policies','SELECT,INSERT,UPDATE')")" == f ]]
# Two separate sessions execute the same lock/snapshot/ledger pattern as the
# domain action; authorization and HTTP/replay are covered by application tests.
cat > "$tmp/admit.sql" <<'SQL'
BEGIN;
SET LOCAL ROLE roxi_commander_web;
SELECT roxi_request_quota_lock('10000000-0000-4000-8000-000000000001',:actor) AS locked \gset
\if :locked
\else
\quit 3
\endif
SELECT (remaining IS NULL OR remaining>0) AS admitted,accepted_at
FROM roxi_request_quota_snapshot('10000000-0000-4000-8000-000000000001',:actor,clock_timestamp()) \gset
\if :admitted
INSERT INTO remote_job_intents(organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,created_at)
VALUES('10000000-0000-4000-8000-000000000001',:'project',:'binding','10000000-0000-4000-8000-000000000002',:actor,gen_random_uuid(),repeat('c',64),'{"kind":"read_file","path":"fixture"}',:'accepted_at')
RETURNING id \gset
INSERT INTO remote_job_intent_events(intent_id,event) VALUES(:'id','created');
SELECT pg_sleep(:hold);
\echo ADMITTED
\else
\echo DENIED
\endif
\if :rollback
ROLLBACK;
\else
COMMIT;
\endif
SQL
p=10000000-0000-4000-8000-000000000003
q=10000000-0000-4000-8000-000000000004
b=10000000-0000-4000-8000-000000000007
c=10000000-0000-4000-8000-000000000008
admit() {
    local name="$1" actor="$2" project="$3" binding="$4" hold="$5" rollback="$6"
    PGAPPNAME="$name" "${qa[@]}" -Atq -v actor="$actor" -v project="$project" -v binding="$binding" -v hold="$hold" -v rollback="$rollback" -f "$tmp/admit.sql"
}
wait_for_event() {
    local name="$1" predicate="$2"
    for _ in {1..50}; do
        if [[ "$("${qa[@]}" -Atq -c "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE application_name='$name' AND $predicate)")" == t ]]; then return 0; fi
        sleep 0.03
    done
    echo "Expected concurrent event not observed: $name" >&2
    return 1
}
admit quota_first 1 "$p" "$b" 3 false >"$tmp/first" & first=$!
wait_for_event quota_first "wait_event='PgSleep'"
admit quota_second 1 "$q" "$c" 0 false >"$tmp/second" & second=$!
wait_for_event quota_second "wait_event_type='Lock'"
admit quota_independent 2 "$q" "$c" 0 false >"$tmp/independent"
wait_for_event quota_first "wait_event='PgSleep'"
wait "$first"; wait "$second"
grep -qx ADMITTED "$tmp/first"
grep -qx DENIED "$tmp/second"
grep -qx ADMITTED "$tmp/independent"
[[ "$("${qa[@]}" -Atq -c "SELECT count(*) FROM remote_job_intents WHERE actor_id=1")" == 1 ]]
# Rollback must not consume a unit. Increase to two; a waiting sibling
# should be allowed when the first admission aborts.
"${qa[@]}" -q -c "UPDATE request_quota_policies SET request_limit=2 WHERE actor_id=1"
admit quota_rollback 1 "$p" "$b" 2 true >"$tmp/rollback" & first=$!
wait_for_event quota_rollback "wait_event='PgSleep'"
admit quota_after_rollback 1 "$q" "$c" 0 false >"$tmp/after" & second=$!
wait_for_event quota_after_rollback "wait_event_type='Lock'"
wait "$first"; wait "$second"
grep -qx ADMITTED "$tmp/after"
[[ "$("${qa[@]}" -Atq -c "SELECT count(*) FROM remote_job_intents WHERE actor_id=1")" == 2 ]]
[[ "$("${qa[@]}" -Atq -c "SELECT count(*) FROM remote_job_intent_events")" == 3 ]]
echo 'PASS: cross-project simultaneous admission, independent account progress, rollback, persisted counts and restricted role grants.'
