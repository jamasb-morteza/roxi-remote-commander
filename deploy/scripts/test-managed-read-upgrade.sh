#!/usr/bin/env bash
# Self-contained, private-socket PostgreSQL 18 QA cluster. Never touches an existing database.
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ "$(id -u)" != 0 ]] || { echo 'Run as an unprivileged developer'; exit 1; }
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]] || { echo 'PostgreSQL 18 required'; exit 1; }
tmp="$(mktemp -d /tmp/roxi-read-upgrade.XXXXXXXX)"
chmod 700 "$tmp"
cleanup() {
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
}
trap cleanup EXIT
mkdir -m 700 "$tmp/socket"
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/data" -U roxi_qa_owner --auth=trust --no-locale >/dev/null
"$bin/pg_ctl" -D "$tmp/data" -l "$tmp/postgres.log" -o "-k $tmp/socket -p 55438 -c listen_addresses='' -c shared_buffers=16MB -c max_connections=8" -w start >/dev/null
db=roxi_remote_commander_read_pilot_qa
psql_base=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 55438 -U roxi_qa_owner)
"${psql_base[@]}" -d postgres -c "CREATE DATABASE $db" >/dev/null
psql_qa=("${psql_base[@]}" -d "$db")
# Read the exact static domain DDL from the versioned Rust migrations.
# Fail closed if a migration ceases to be one static unprepared SQL string.
python3 - "$tmp" <<'PY'
from pathlib import Path
import re,sys
root=Path('database/migrations')
names=[
'2026_12_07_210000_create_organizations',
'2026_12_07_210001_create_device_enrollments',
'2026_12_07_213000_create_projects_and_workspaces',
'2026_12_07_214000_create_agent_profiles',
'2026_12_07_215000_create_device_credentials',
'2026_12_07_220000_create_device_sessions',
'2026_12_08_010000_create_remote_job_intents',
'2026_12_08_010001_extend_read_intent_leases',
'2026_12_08_020000_create_device_certificate_pins',
'2026_12_08_020001_create_managed_certificate_issuance',
'2026_12_08_020002_harden_managed_certificate_rate_limits',
'2026_12_09_010000_add_managed_read_lease_fences',
]
def ddl(name):
    text=(root/(name+'.rs')).read_text()
    matches=re.findall(r'db::query!\(tx,\s*"([^"\\]*)"\)\.unprepared\(\)',text,re.S)
    assert len(matches)==1, name
    return matches[0].replace('{{','{').replace('}}','}')
tmp=Path(sys.argv[1])
(tmp/'before.sql').write_text('CREATE TABLE users(id bigint PRIMARY KEY,email_verified_at timestamptz);\n'+'\n'.join(map(ddl,names[:-1])))
(tmp/'upgrade.sql').write_text('BEGIN;\n'+ddl(names[-1])+'\nCOMMIT;\n')
PY
"${psql_qa[@]}" -f "$tmp/before.sql" >/dev/null
"${psql_qa[@]}" -f tests/fixtures/managed-read-upgrade-before.sql >/dev/null
"${psql_qa[@]}" -f "$tmp/upgrade.sql" >/dev/null
"${psql_qa[@]}" <<'SQL'
CREATE ROLE roxi_transport NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS;
GRANT USAGE ON SCHEMA public TO roxi_transport;
GRANT SELECT ON TABLE users,organization_memberships,agent_profiles,devices,device_certificate_pins,device_certificate_approvals,device_certificate_issuances,device_auth_challenges,device_credentials,device_sessions TO roxi_transport;
GRANT INSERT ON TABLE device_certificate_pins,device_certificate_issuances,device_auth_challenges,device_credentials,device_sessions TO roxi_transport;
GRANT UPDATE ON TABLE devices,device_certificate_pins,device_certificate_approvals,device_auth_challenges,device_credentials,device_sessions TO roxi_transport;
SQL
"${psql_qa[@]}" -v dbname="$db" -f deploy/sql/managed-transport-row-lock-grants.sql
"${psql_qa[@]}" -f deploy/sql/managed-read-pilot-qa-grants.sql
"${psql_qa[@]}" -f tests/fixtures/managed-read-upgrade-after.sql
