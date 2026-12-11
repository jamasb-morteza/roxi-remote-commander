#!/usr/bin/env bash
# Full framework/provider migrations and real authenticated transport, in a
# disposable isolated cluster with independent password-authenticated roles.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ $(id -u) != 0 ]] || { echo 'Run unprivileged'; exit 2; }
[[ -x "${ROXI_NATIVE_QA_BINARY:-}" ]] || { echo 'Use the explicit developer fixture harness'; exit 2; }
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]] || { echo 'PostgreSQL 18 required'; exit 2; }
umask 077
tmp="$(mktemp -d /tmp/roxi-runtime-staging.XXXXXXXX)"
cleanup() {
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
}
trap cleanup EXIT
mkdir "$tmp/socket"
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/data" -U roxi_stage_admin --auth-local=trust --auth-host=scram-sha-256 --encoding=UTF8 --no-locale >/dev/null
"$bin/pg_ctl" -D "$tmp/data" -l "$tmp/postgres.log" -o "-k $tmp/socket -p 55440 -c listen_addresses=127.0.0.1 -c shared_buffers=16MB -c max_connections=30" -w start >/dev/null
db=roxi_remote_commander_operational_qa
base=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 55440 -U roxi_stage_admin)
qa=("${base[@]}" -d "$db")
owner_pw=$(openssl rand -hex 24)
issuer_pw=$(openssl rand -hex 24)
gateway_pw=$(openssl rand -hex 24)
jobs_pw=$(openssl rand -hex 24)
# Secrets never printed, passed only to private socket psql via stdin.
"${base[@]}" -d postgres -q <<SQL
CREATE ROLE roxi_test LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS PASSWORD '$owner_pw';
CREATE ROLE roxi_qa_issuer LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS PASSWORD '$issuer_pw';
CREATE ROLE roxi_qa_gateway LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS PASSWORD '$gateway_pw';
CREATE ROLE roxi_operational_transport NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOBYPASSRLS;
SQL
export ROXI_QA_RESTRICTED_RUNTIME=1
export ROXI_QA_OWNER_URL="postgres://roxi_test:$owner_pw@127.0.0.1:55440/$db"
export ROXI_QA_ISSUER_URL="postgres://roxi_qa_issuer:$issuer_pw@127.0.0.1:55440/$db"
export ROXI_QA_GATEWAY_URL="postgres://roxi_qa_gateway:$gateway_pw@127.0.0.1:55440/$db"
export ROXI_QA_JOBS_URL="postgres://roxi_operational_transport:$jobs_pw@127.0.0.1:55440/$db"
export ROXI_QA_PROCESS_ONLY=1
for mode in "${@:-executable_live}"; do
    "${base[@]}" -d postgres -q -c "CREATE DATABASE $db OWNER roxi_test"
    "${qa[@]}" -q -c "REVOKE CONNECT,TEMP ON DATABASE $db FROM PUBLIC; GRANT CONNECT ON DATABASE $db TO roxi_qa_issuer,roxi_qa_gateway,roxi_operational_transport"
    cargo run --locked -j 2 --features qa-restricted-runtime --example qa_operational_migrate -- migrate --force
    "${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >/dev/null
    "${qa[@]}" -f deploy/sql/restricted-transport-staging-qa.sql >/dev/null
    "${qa[@]}" -f tests/fixtures/restricted-runtime-evidence.sql >/dev/null
    "${base[@]}" -d postgres -q <<SQL
ALTER ROLE roxi_operational_transport LOGIN PASSWORD '$jobs_pw';
SQL
    ROXI_QA_PROCESS_RECOVERY="$mode" cargo test --locked -j 2 --features qa-restricted-runtime --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    "${qa[@]}" -c "SELECT lane,login_role,event,count(*) FROM qa_runtime_evidence GROUP BY lane,login_role,event ORDER BY lane,event"
    [[ "$("${qa[@]}" -Atq -c "SELECT count(DISTINCT lane) FROM qa_runtime_evidence")" == 3 ]]
    # Exact committed row/event content, not just counts.
    digest_sql="SELECT md5(coalesce((SELECT string_agg(to_jsonb(j)::text,E'\\n' ORDER BY id) FROM remote_job_intents j),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(e)::text,E'\\n' ORDER BY seq) FROM remote_job_intent_events e),''))"
    before=$("${qa[@]}" -Atq -c "$digest_sql")
    [[ "$("${qa[@]}" -Atq -c "SELECT count(*) FROM pg_stat_activity WHERE usename='roxi_operational_transport'")" == 0 ]]
    # Rollback removes LOGIN first; active test process and all its pools
    # have exited, so no outstanding operational transactions exist.
    "${base[@]}" -d postgres -q -c 'ALTER ROLE roxi_operational_transport NOLOGIN'
    "${qa[@]}" -f deploy/sql/operational-transport-qa-revoke.sql >/dev/null
    [[ "$("${qa[@]}" -Atq -c "$digest_sql")" == "$before" ]]
    [[ "$("${qa[@]}" -Atq -c "SELECT NOT rolcanlogin AND NOT has_any_column_privilege(rolname,'remote_job_intents','SELECT,INSERT,UPDATE') FROM pg_roles WHERE rolname='roxi_operational_transport'")" == t ]]
    # Existing issuer and gateway remain able to read their own session data
    # after job privileges are removed; the gateway cannot read jobs.
    [[ "$(PGPASSWORD="$gateway_pw" "$bin/psql" -XAtq -v ON_ERROR_STOP=1 -h 127.0.0.1 -p 55440 -U roxi_qa_gateway -d "$db" -c 'SELECT count(id)>0 FROM device_sessions')" == t ]]
    "${qa[@]}" -Atq -c "SELECT 'Staged rollback retained exact history of '||count(*)||' job rows' FROM remote_job_intents"
    "${base[@]}" -d postgres -q -c "DROP DATABASE $db"
done
echo 'PASS: full migration and separate staged transport identities'
