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
source deploy/scripts/qa-stage-port-lock.sh
tmp="$(mktemp -d /tmp/roxi-runtime-staging.XXXXXXXX)"
cleanup() {
    local status=$?
    trap - EXIT
    if [[ "${ROXI_QA_COMBINED:-0}" == 1 && "${ROXI_QA_INTEGRATED_ROOT:-}" == "$tmp/services" ]]; then
        bash deploy/scripts/qa-integrated-containers.sh cleanup || status=1
    fi
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
    exit "$status"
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
integrated="${ROXI_QA_INTEGRATED:-0}"
[[ "$integrated" == 0 || "$integrated" == 1 ]]
if [[ "${ROXI_QA_COMBINED:-0}" == 1 ]]; then
    [[ "$integrated" == 1 && $# -le 1 ]] || { echo 'Combined fixture requires integrated mode and a single workload'; exit 2; }
fi
if [[ "${ROXI_QA_INGRESS:-0}" == 1 ]]; then
    [[ "$integrated" == 1 && "${ROXI_QA_COMBINED:-0}" == 1 ]] || { echo 'Ingress fixture requires combined mode'; exit 2; }
fi
if [[ "${ROXI_QA_NETWORK:-0}" == 1 ]]; then
    [[ "${ROXI_QA_INGRESS:-0}" == 1 ]] || { echo 'Network fixture requires authenticated ingress'; exit 2; }
fi
if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 ]]; then
    [[ "${ROXI_QA_NETWORK:-0}" == 1 ]] || { echo 'Job IPC fixture requires isolated network mode'; exit 2; }
fi
if [[ "$integrated" == 1 ]]; then
    # The independent service path is deliberately limited to unfaulted
    # executable workloads; in-process fault injection remains separate.
    for mode in "${@:-executable_live}"; do
        [[ "$mode" == executable_git || "$mode" == executable_live || "$mode" == executable_legacy ||
            ( ( "$mode" == executable_ipc_crash || "$mode" == mixed_ipc || "$mode" == mixed_ipc_prepared || "$mode" == mixed_ipc_ack || "$mode" == mixed_ipc_drain || "$mode" == mixed_ipc_output || "$mode" == mixed_ipc_executable || "$mode" == mixed_ipc_files ) && "${ROXI_QA_JOB_IPC:-0}" == 1 ) ]] || exit 2
    done
    export ROXI_QA_INTEGRATED_ROOT="$tmp/services"
    mkdir "$ROXI_QA_INTEGRATED_ROOT"
    for role in roxi_qa_issuer roxi_qa_gateway roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
        root="$ROXI_QA_INTEGRATED_ROOT/$role"
        mkdir "$root" "$root/resources"
        touch "$root/stage-marker"
        ln -s "$PWD/public" "$root/public"
        ln -s "$PWD/resources/views" "$root/resources/views"
        case "$role" in
            roxi_qa_issuer) password=$issuer_pw;;
            roxi_qa_gateway) password=$gateway_pw;;
            *)
                password=$(openssl rand -hex 24)
                "${base[@]}" -d postgres -q <<SQL
CREATE ROLE $role LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS PASSWORD '$password';
SQL
                ;;
        esac
        printf '%s\n' "DATABASE_URL=postgres://$role:$password@127.0.0.1:55440/$db" "APP_KEY=base64:$(openssl rand -base64 32)" > "$root/service.credentials"
    done
    if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 ]]; then
        root="$ROXI_QA_INTEGRATED_ROOT/roxi_operational_transport"
        mkdir "$root"
        printf '%s\n' "DATABASE_URL=$ROXI_QA_JOBS_URL" "APP_KEY=base64:$(openssl rand -base64 32)" > "$root/service.credentials"
    else
        printf '%s\n' "$ROXI_QA_JOBS_URL" > "$ROXI_QA_INTEGRATED_ROOT/roxi_qa_gateway/jobs.credentials"
    fi
    cargo build --locked -j2 --features qa-restricted-runtime --example qa_service_runtime
    export ROXI_QA_INTEGRATED_EXE="$(realpath target/debug/examples/qa_service_runtime)"
fi

for mode in "${@:-executable_live}"; do
    "${base[@]}" -d postgres -q -c "CREATE DATABASE $db OWNER roxi_test"
    "${qa[@]}" -q -c "REVOKE CONNECT,TEMP ON DATABASE $db FROM PUBLIC; GRANT CONNECT ON DATABASE $db TO roxi_qa_issuer,roxi_qa_gateway,roxi_operational_transport"
    cargo run --locked -j 2 --features qa-restricted-runtime --example qa_operational_migrate -- migrate --force
    "${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >/dev/null
    "${qa[@]}" -f deploy/sql/restricted-transport-staging-qa.sql >/dev/null
    if [[ "$integrated" == 1 ]]; then
        for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
            "${base[@]}" -d postgres -q -c "ALTER ROLE $role LOGIN"
        done
        "${qa[@]}" -q -c 'GRANT CONNECT ON DATABASE roxi_remote_commander_operational_qa TO roxi_qa_web,roxi_qa_mcp,roxi_qa_worker,roxi_qa_scheduler'
        "${qa[@]}" -f deploy/sql/restricted-application-staging-qa.sql >/dev/null
        "${qa[@]}" -f deploy/sql/restricted-application-acl-assert.sql >/dev/null
        "${qa[@]}" -f tests/fixtures/integrated-runtime-evidence.sql >/dev/null
    fi

    if [[ "$mode" == mixed_ipc_drain ]]; then
        [[ -x "${ROXI_QA_ARCHIVED_IPC_EXE:?}" ]]
        "${qa[@]}" -f deploy/sql/restricted-job-drain-qa.sql >/dev/null
    fi
    "${qa[@]}" -f tests/fixtures/restricted-runtime-evidence.sql >/dev/null
    "${base[@]}" -d postgres -q <<SQL
ALTER ROLE roxi_operational_transport LOGIN PASSWORD '$jobs_pw';
SQL
    if ! ROXI_QA_PROCESS_RECOVERY="$mode" cargo test --locked -j 2 --features qa-restricted-runtime --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture; then
        if [[ "$integrated" == 1 ]]; then
            for role in roxi_qa_issuer roxi_qa_gateway roxi_qa_web roxi_qa_mcp; do
                echo "QA diagnostics: $role"
                if [[ "${ROXI_QA_COMBINED:-0}" == 1 ]]; then
                    bash deploy/scripts/qa-integrated-containers.sh logs "$role" 2>&1 | grep -E 'QA SERVICE|QA job rejected|QA gateway auth rejected|panicked|permission denied' | tail -15 || true
                    continue
                fi
                grep -E 'QA SERVICE|QA job rejected|QA gateway auth rejected|panicked|permission denied' "$ROXI_QA_INTEGRATED_ROOT/$role/service.log" | tail -15 || true
            done
            "${qa[@]}" -c "SELECT id,state,operation->>'kind' AS kind,process_authorized_at IS NOT NULL AS authorized,receipt IS NOT NULL AS received FROM remote_job_intents"
            "${qa[@]}" -c "SELECT intent_id,event FROM remote_job_intent_events ORDER BY seq"
        fi
        exit 1
    fi
    "${qa[@]}" -c "SELECT lane,login_role,event,count(*) FROM qa_runtime_evidence GROUP BY lane,login_role,event ORDER BY lane,event"
    [[ "$("${qa[@]}" -Atq -c "SELECT count(DISTINCT lane) FROM qa_runtime_evidence")" == 3 ]]
    if [[ "$integrated" == 1 ]]; then
        "${qa[@]}" -c "SELECT lane,login_role,event,count(*) FROM qa_integrated_evidence GROUP BY lane,login_role,event ORDER BY lane,event"
        [[ "$("${qa[@]}" -Atq -c "SELECT count(DISTINCT lane) FROM qa_integrated_evidence")" == 4 ]]
    fi

    # Exact committed row/event content, not just counts.
    digest_sql="SELECT md5(coalesce((SELECT string_agg(to_jsonb(j)::text,E'\\n' ORDER BY id) FROM remote_job_intents j),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(e)::text,E'\\n' ORDER BY seq) FROM remote_job_intent_events e),''))"
    if [[ "$integrated" == 1 ]]; then
        digest_sql="$digest_sql||'|'||md5(coalesce((SELECT string_agg(to_jsonb(q)::text,E'\\n' ORDER BY organization_id,actor_id) FROM request_quota_policies q),''))"
        # Capture the exact explicit grant set for five roles, independent of
        # ACL array ordering. Includes column, relation, sequence, routine,
        # schema and database ACLs. PUBLIC grants are separately fenced.
        acl_sql="WITH grants AS (
          SELECT 'relation:'||c.oid::text AS object,a.* FROM pg_class c CROSS JOIN LATERAL aclexplode(c.relacl) a
          UNION ALL SELECT 'column:'||c.attrelid||':'||c.attnum,a.* FROM pg_attribute c CROSS JOIN LATERAL aclexplode(c.attacl) a
          UNION ALL SELECT 'routine:'||c.oid,a.* FROM pg_proc c CROSS JOIN LATERAL aclexplode(c.proacl) a
          UNION ALL SELECT 'schema:'||c.oid,a.* FROM pg_namespace c CROSS JOIN LATERAL aclexplode(c.nspacl) a
          UNION ALL SELECT 'database:'||c.oid,a.* FROM pg_database c CROSS JOIN LATERAL aclexplode(c.datacl) a WHERE c.datname=current_database()
        ) SELECT md5(coalesce(string_agg(object||':'||grantor||':'||grantee||':'||privilege_type||':'||is_grantable,E'\\n' ORDER BY object,grantor,grantee,privilege_type,is_grantable),'')) FROM grants WHERE grantee IN (SELECT oid FROM pg_roles WHERE rolname IN ('roxi_qa_web','roxi_qa_mcp','roxi_qa_worker','roxi_qa_scheduler','roxi_operational_transport'))"
        acl_before=$("${qa[@]}" -Atq -c "$acl_sql")
    fi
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
    if [[ "$integrated" == 1 ]]; then
        for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
            "${base[@]}" -d postgres -q -c "ALTER ROLE $role NOLOGIN"
        done
        "${qa[@]}" -f deploy/sql/restricted-application-staging-revoke-qa.sql >/dev/null
        [[ "$("${qa[@]}" -Atq -c "$digest_sql")" == "$before" ]]
        for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
            "${base[@]}" -d postgres -q -c "ALTER ROLE $role LOGIN"
        done
        "${qa[@]}" -q -c 'GRANT CONNECT ON DATABASE roxi_remote_commander_operational_qa TO roxi_qa_web,roxi_qa_mcp,roxi_qa_worker,roxi_qa_scheduler'
        "${qa[@]}" -f deploy/sql/restricted-application-staging-qa.sql >/dev/null
        "${qa[@]}" -f deploy/sql/restricted-application-acl-assert.sql >/dev/null
        "${qa[@]}" -f deploy/sql/operational-transport-qa-grants.sql >/dev/null
        [[ "$("${qa[@]}" -Atq -c "$acl_sql")" == "$acl_before" ]]
        [[ "$("${qa[@]}" -Atq -c "$digest_sql")" == "$before" ]]
        # Retire roles once more. This is ACL regrant, not a binary downgrade.
        for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
            "${base[@]}" -d postgres -q -c "ALTER ROLE $role NOLOGIN"
        done
        "${qa[@]}" -f deploy/sql/restricted-application-staging-revoke-qa.sql >/dev/null
        "${qa[@]}" -f deploy/sql/operational-transport-qa-revoke.sql >/dev/null
        [[ "$("${qa[@]}" -Atq -c "$digest_sql")" == "$before" ]]
        echo 'PASS: shared-stage five-role rollback/regrant exact ACL and job/event/quota history'
    fi
    "${qa[@]}" -Atq -c "SELECT 'Staged rollback retained exact history of '||count(*)||' job rows' FROM remote_job_intents"
    "${base[@]}" -d postgres -q -c "DROP DATABASE $db"
done
echo 'PASS: full migration and separate staged transport identities'
