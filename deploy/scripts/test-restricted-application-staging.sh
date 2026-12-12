#!/usr/bin/env bash
# Four independent application processes, real HTTPS and native Laravel CLI.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ $(id -u) != 0 ]] || { echo 'Run unprivileged'; exit 2; }
bin="$(pg_config --bindir)"
[[ "$("$bin/postgres" --version)" == *" 18."* ]]
umask 077
source deploy/scripts/qa-stage-port-lock.sh
tmp="$(mktemp -d /tmp/roxi-application-stage.XXXXXXXX)"
web_pid= mcp_pid=
container_mode="${ROXI_QA_CONTAINER_MODE:-0}"
[[ "$container_mode" == 0 || "$container_mode" == 1 ]]
if [[ "$container_mode" == 1 ]]; then
    source deploy/scripts/restricted-application-container-qa.sh
fi
cleanup() {
    for pid in "$web_pid" "$mcp_pid"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    if [[ "$container_mode" == 1 ]]; then stage_container_cleanup; fi
    "$bin/pg_ctl" -D "$tmp/data" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf -- "$tmp"
}
trap cleanup EXIT
mkdir "$tmp/socket"
touch "$tmp/stage-marker"
ln -s "$PWD/public" "$tmp/public"
mkdir "$tmp/resources"
ln -s "$PWD/resources/views" "$tmp/resources/views"
unset PGHOST PGHOSTADDR PGPORT PGDATABASE PGUSER PGPASSWORD PGSERVICE PGSERVICEFILE PGOPTIONS PGSSLMODE PGREQUIREAUTH
"$bin/initdb" -D "$tmp/data" -U roxi_stage_admin --auth-local=trust --auth-host=scram-sha-256 --encoding=UTF8 --no-locale >/dev/null
"$bin/pg_ctl" -D "$tmp/data" -l "$tmp/postgres.log" -o "-k $tmp/socket -p 55444 -c listen_addresses=127.0.0.1 -c shared_buffers=16MB -c max_connections=35" -w start >/dev/null
db=roxi_remote_commander_operational_qa
base=("$bin/psql" -X -v ON_ERROR_STOP=1 -h "$tmp/socket" -p 55444 -U roxi_stage_admin)
qa=("${base[@]}" -d "$db")
declare -A passwords keys
roles=(roxi_test roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler)
for role in "${roles[@]}"; do
    passwords[$role]=$(openssl rand -hex 24)
    keys[$role]="base64:$(openssl rand -base64 32)"
    "${base[@]}" -d postgres -q <<SQL
CREATE ROLE $role LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS PASSWORD '${passwords[$role]}';
SQL
done
"${base[@]}" -d postgres -q -c "CREATE DATABASE $db OWNER roxi_test"
"${qa[@]}" -q -c "REVOKE CONNECT,TEMP ON DATABASE $db FROM PUBLIC; GRANT CONNECT ON DATABASE $db TO roxi_qa_web,roxi_qa_mcp,roxi_qa_worker,roxi_qa_scheduler"
cargo build --locked -j 2 --features qa-restricted-runtime --example qa_service_runtime
exe="$(realpath target/debug/examples/qa_service_runtime)"
current_exe="$exe"
if [[ -n "${ROXI_QA_PREVIOUS_HUB:-}" ]]; then
    [[ "$container_mode" == 0 && "$ROXI_QA_PREVIOUS_HUB" == /tmp/roxi-legacy-hub.*/target/debug/examples/qa_service_runtime && -x "$ROXI_QA_PREVIOUS_HUB" ]]
    [[ "$(sha256sum "$current_exe" | cut -d' ' -f1)" != "$(sha256sum "$ROXI_QA_PREVIOUS_HUB" | cut -d' ' -f1)" ]]
fi
# Shell built-in writes a 0600 file; neither database URL nor app key is argv.
for role in "${roles[@]}"; do
    printf '%s\n' "DATABASE_URL=postgres://$role:${passwords[$role]}@127.0.0.1:55444/$db" "APP_KEY=${keys[$role]}" > "$tmp/$role.credentials"
done

# Child environments contain only the selected role's credentials. No owner
# secret, inherited .env, proxy or unrelated credentials passed to children.
run_role() {
    local role=$1; shift
    if [[ "$container_mode" == 1 && "$role" != roxi_test ]]; then
        stage_container_run "$role" "$@"
        return
    fi
    env -i PATH="$PATH" HOME="$tmp" LANG=C.UTF-8 ROXI_QA_RESTRICTED_RUNTIME=1 ROXI_QA_SERVICE_ROOT="$tmp" ROXI_QA_SERVICE_ROLE="$role" ROXI_QA_SERVICE_CREDENTIAL_FILE="$tmp/$role.credentials" "$exe" "$@"
}
run_role roxi_test migrate --force
"${qa[@]}" -f deploy/sql/restricted-application-staging-qa.sql >/dev/null
"${qa[@]}" -f deploy/sql/restricted-application-acl-assert.sql >/dev/null
run_role roxi_test seed
# Confirm actual SQLSTATE 42501, not a misspelled column or failed connection.
denied() {
    local role=$1 sql=$2 output
    if output=$(PGPASSWORD="${passwords[$role]}" "$bin/psql" -XAtq -v ON_ERROR_STOP=1 -v VERBOSITY=verbose -h 127.0.0.1 -p 55444 -U "$role" -d "$db" -c "$sql" 2>&1); then
        echo "Unexpected permission: $role $sql"; exit 1
    fi
    [[ "$output" == *'42501:'* ]] || { echo "Expected permission denial: $role $sql"; exit 1; }
    echo "PASS: denied $role $sql"
}
denied roxi_qa_mcp 'SELECT password FROM users'
denied roxi_qa_mcp 'SELECT token_digest FROM device_credentials'
denied roxi_qa_mcp 'UPDATE oauth_grants SET expires_at=now() WHERE false'
denied roxi_qa_mcp 'UPDATE mcp_local_account_bindings SET can_submit=true WHERE false'
denied roxi_qa_mcp "UPDATE workspace_grants SET capability='execute' WHERE false"
denied roxi_qa_mcp 'UPDATE remote_job_intents SET process_authorized_at=now() WHERE false'
denied roxi_qa_mcp 'UPDATE request_quota_policies SET request_limit=999 WHERE false'
denied roxi_qa_web 'UPDATE mcp_local_account_bindings SET can_submit=true WHERE false'
denied roxi_qa_web 'UPDATE remote_job_intents SET receipt=NULL WHERE false'
denied roxi_qa_web 'UPDATE device_credentials SET token_digest=token_digest WHERE false'
denied roxi_qa_web 'UPDATE device_credentials SET expires_at=now() WHERE false'
denied roxi_qa_web 'UPDATE device_certificate_pins SET fingerprint=fingerprint WHERE false'
denied roxi_qa_web 'UPDATE device_auth_challenges SET nonce=nonce WHERE false'
denied roxi_qa_web 'UPDATE device_sessions SET generation=1 WHERE false'
denied roxi_qa_web 'UPDATE device_sessions SET last_seen_at=now() WHERE false'
denied roxi_qa_mcp 'DELETE FROM device_credentials WHERE false'
denied roxi_qa_worker 'DELETE FROM device_enrollments WHERE false'
denied roxi_qa_scheduler 'UPDATE device_credentials SET expires_at=now() WHERE false'
denied roxi_qa_scheduler 'UPDATE device_enrollments SET approved_at=now() WHERE false'
denied roxi_qa_scheduler 'UPDATE device_sessions SET last_seen_at=now() WHERE false'
denied roxi_qa_scheduler 'DELETE FROM remote_job_intents WHERE false'

denied roxi_qa_worker 'SELECT secret_hash FROM api_tokens'
denied roxi_qa_worker 'SELECT id FROM remote_job_intents'
denied roxi_qa_worker 'SELECT password FROM users'
denied roxi_qa_scheduler 'SELECT secret_hash FROM api_tokens'
denied roxi_qa_scheduler 'SELECT token_digest FROM device_credentials'
denied roxi_qa_scheduler 'UPDATE remote_job_intents SET process_authorized_at=now() WHERE false'
denied roxi_qa_scheduler 'DELETE FROM remote_job_intent_events WHERE false'
for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
    denied "$role" 'CREATE TABLE public.qa_forbidden(id integer)'
    denied "$role" 'DELETE FROM migrations WHERE false'
done
# Owner creates a maintenance fixture separate from the MCP submitted job.
"${qa[@]}" <<'SQL' >/dev/null
INSERT INTO remote_job_intents(organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,state,dispatch_id,claimed_at,lease_expires_at)
SELECT b.organization_id,b.project_id,b.id,b.device_id,g.user_id,gen_random_uuid(),repeat('e',64),'{"kind":"read_file","path":"expired.txt"}','claimed',gen_random_uuid(),clock_timestamp()-interval '2 minutes',clock_timestamp()-interval '1 second'
FROM workspace_device_bindings b JOIN workspace_grants g ON g.binding_id=b.id;
INSERT INTO remote_job_intent_events(intent_id,event) SELECT id,'created' FROM remote_job_intents;
INSERT INTO device_auth_challenges(device_id,nonce,expires_at) SELECT id,repeat('a',64),clock_timestamp()-interval '2 days' FROM devices;
SQL
"${qa[@]}" -f tests/fixtures/restricted-maintenance-fixture.sql >/dev/null
# Genuine populated-row denial probes, not a syntax error or empty table.
for table in device_auth_challenges device_credentials device_enrollments device_resource_samples google_login_replays; do
    denied roxi_qa_scheduler "DELETE FROM $table"
done
denied roxi_qa_scheduler "UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason='timeout'"
denied roxi_qa_scheduler "UPDATE remote_job_intents SET state='unknown',finished_at=clock_timestamp()"
denied roxi_qa_scheduler "INSERT INTO remote_job_intent_events(intent_id,event) VALUES(gen_random_uuid(),'unknown')"
denied roxi_qa_scheduler 'SELECT id FROM device_sessions'
denied roxi_qa_scheduler 'SELECT id FROM remote_job_intents'
denied roxi_qa_web "UPDATE device_certificate_approvals SET csr_digest=repeat('a',64)"
denied roxi_qa_web 'UPDATE device_certificate_approvals SET device_id=gen_random_uuid()'
denied roxi_qa_web 'UPDATE device_certificate_approvals SET created_at=now()'
denied roxi_qa_web 'INSERT INTO device_certificate_revocations(revoked_at) VALUES(now())'
for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker; do
    for routine in prune_sessions prune_credentials prune_observations prune_google_logins expire_read_leases; do
        denied "$role" "SELECT public.roxi_qa_$routine()"
    done
done
# The owner-only fixture also includes an unexpired lease. Neither direct
# Scheduler SQL nor its fixed expiry operation may change this job.
"${qa[@]}" -q -c "INSERT INTO remote_job_intents(organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,state,dispatch_id,claimed_at,lease_expires_at)
 SELECT b.organization_id,b.project_id,b.id,b.device_id,g.user_id,gen_random_uuid(),repeat('f',64),'{\"kind\":\"read_file\",\"path\":\"fresh.txt\"}','claimed',gen_random_uuid(),clock_timestamp(),clock_timestamp()+interval '10 minutes' FROM workspace_device_bindings b JOIN workspace_grants g ON g.binding_id=b.id"
# Call the actual authority while the fixture's legitimate session is live.
[[ "$(PGPASSWORD="${passwords[roxi_qa_scheduler]}" "$bin/psql" -XAtq -v ON_ERROR_STOP=1 -h 127.0.0.1 -p 55444 -U roxi_qa_scheduler -d "$db" -c 'SELECT public.roxi_qa_prune_sessions()')" == 0 ]]
echo 'PASS: fresh session retained by fixed authority'

"${qa[@]}" -f tests/fixtures/restricted-application-evidence.sql >/dev/null
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=127.0.0.1' -addext 'subjectAltName=IP:127.0.0.1' -keyout "$tmp/key.pem" -out "$tmp/cert.pem" 2>/dev/null
openssl x509 -in "$tmp/cert.pem" -outform DER -out "$tmp/cert.der"
openssl pkcs8 -topk8 -nocrypt -in "$tmp/key.pem" -outform DER -out "$tmp/key.der"
if [[ "$container_mode" == 1 ]]; then stage_container_prepare; fi
# Start the executable directly in host mode so PID ownership is exact.
start_role() {
    local role=$1
    if [[ "$container_mode" == 1 ]]; then
        stage_container_start "$role" serve-private
        started=
        return
    fi
    env -i PATH="$PATH" HOME="$tmp" LANG=C.UTF-8 ROXI_QA_RESTRICTED_RUNTIME=1 ROXI_QA_SERVICE_ROOT="$tmp" ROXI_QA_SERVICE_ROLE="$role" ROXI_QA_SERVICE_CREDENTIAL_FILE="$tmp/$role.credentials" "$exe" serve-private >"$tmp/$role.log" 2>&1 &
    started=$!
}
start_services() {
    start_role roxi_qa_web; web_pid=$started
    start_role roxi_qa_mcp; mcp_pid=$started
    for role in roxi_qa_web roxi_qa_mcp; do
        if [[ "$container_mode" == 1 ]]; then
            stage_container_ready "$role"
        else
            for _ in {1..100}; do
                grep -q 'QA SERVICE READY' "$tmp/$role.log" && break
                sleep .1
            done
            grep 'QA SERVICE READY' "$tmp/$role.log"
        fi
    done
    if [[ "$container_mode" == 1 ]]; then
        stage_container_assert roxi_qa_web; local web_uid=$stage_uid
        stage_container_assert roxi_qa_mcp
        [[ "$web_uid" != "$stage_uid" ]]
        echo 'PASS: Web and MCP have distinct host UIDs'
    fi
}
stop_services() {
    if [[ "$container_mode" == 1 ]]; then
        stage_container_stop roxi_qa_web
        stage_container_stop roxi_qa_mcp
    else
        kill "$web_pid" "$mcp_pid"
        wait "$web_pid" || true; wait "$mcp_pid" || true
        web_pid= mcp_pid=
    fi
}
start_services
if ! python3 tests/fixtures/restricted-application-client.py "$tmp"; then
    # Application errors only. Never dump raw SQL binds or OAuth token material.
    tail -n 25 "$tmp/roxi_qa_web.log" "$tmp/roxi_qa_mcp.log"
    exit 1
fi
# Restart both private services; the original encrypted session must survive,
# and the revoked MCP token must not become usable again.
stop_services
if [[ -n "${ROXI_QA_PREVIOUS_HUB:-}" ]]; then
    release_digest="SELECT md5(coalesce((SELECT string_agg(to_jsonb(j)::text,E'\\n' ORDER BY id) FROM remote_job_intents j),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(e)::text,E'\\n' ORDER BY seq) FROM remote_job_intent_events e),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(q)::text,E'\\n' ORDER BY organization_id,actor_id) FROM request_quota_policies q),''))"
    before_release=$("${qa[@]}" -Atq -c "$release_digest")
    exe="$ROXI_QA_PREVIOUS_HUB"
    start_services
    python3 tests/fixtures/restricted-application-client.py "$tmp" --after-restart --keep-restart-fixture
    stop_services
    [[ "$("${qa[@]}" -Atq -c "$release_digest")" == "$before_release" ]]
    echo 'PASS: archived Hub rollback retained authenticated session, revoked-token denial and exact job/event/quota history'
    exe="$current_exe"
fi
start_services
python3 tests/fixtures/restricted-application-client.py "$tmp" --after-restart
if [[ -n "${ROXI_QA_PREVIOUS_HUB:-}" ]]; then
    [[ "$("${qa[@]}" -Atq -c "$release_digest")" == "$before_release" ]]
    echo 'PASS: current Hub upgrade retained session, revocation and exact history'
fi
if [[ "$container_mode" == 1 ]]; then
    stage_container_start roxi_qa_worker queue:work database --queue diagnostics --sleep 1 --concurrency 1
    stage_container_start roxi_qa_scheduler schedule:work
    stage_container_ready roxi_qa_worker
    stage_container_ready roxi_qa_scheduler
    # All four real runtime containers coexist in independent host UID ranges.
    all_uids=()
    for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
        stage_container_assert "$role"
        all_uids+=("$stage_uid")
    done
    [[ "$(printf '%s\n' "${all_uids[@]}" | sort -u | wc -l)" == 4 ]]
    echo 'PASS: four concurrent application services have distinct host UIDs'
    run_role roxi_qa_web roxi:queue-probe
    for _ in {1..100}; do
        podman logs "$stage_prefix-roxi_qa_worker" >"$tmp/worker.log" 2>&1
        if grep -q ROXI_NATIVE_QUEUE_PROBE_COMPLETED "$tmp/worker.log" && [[ "$("${qa[@]}" -Atq -c 'SELECT count(*) FROM jobs')" == 0 ]]; then
            break
        fi
        sleep .1
    done
    grep ROXI_NATIVE_QUEUE_PROBE_COMPLETED "$tmp/worker.log"
    [[ "$("${qa[@]}" -Atq -c 'SELECT count(*) FROM jobs')" == 0 ]]
else
    run_role roxi_qa_web roxi:queue-probe
    run_role roxi_qa_worker queue:work database --queue diagnostics --sleep 1 --concurrency 1 --stop-when-empty
fi
# Age the fixture only after the actual MCP request has checked liveness.
"${qa[@]}" -q -c "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '90 seconds'"
run_role roxi_qa_scheduler roxi:expire-read-leases
run_role roxi_qa_scheduler roxi:prune-sessions
run_role roxi_qa_scheduler roxi:prune-credentials
run_role roxi_qa_scheduler roxi:prune-observations
run_role roxi_qa_scheduler roxi:prune-google-logins
run_role roxi_qa_scheduler schedule:run
"${qa[@]}" -c "SELECT lane,login_role,event,count(*) FROM qa_application_evidence GROUP BY lane,login_role,event ORDER BY lane,event"
[[ "$("${qa[@]}" -Atq -c "SELECT count(DISTINCT lane) FROM qa_application_evidence")" == 4 ]]
[[ "$("${qa[@]}" -Atq -c "SELECT (SELECT count(*) FROM jobs)=0 AND (SELECT count(*) FROM failed_jobs)=0 AND (SELECT count(*) FROM remote_job_intents WHERE state='unknown')=1 AND (SELECT count(*) FROM remote_job_intents WHERE state='cancelled')=1 AND (SELECT count(*) FROM device_sessions WHERE close_reason='timeout')=1 AND (SELECT count(*) FROM device_auth_challenges WHERE expires_at<clock_timestamp())=0")" == t ]]
[[ "$("${qa[@]}" -Atq -f tests/fixtures/restricted-maintenance-assert.sql)" == t ]]
[[ "$("${qa[@]}" -Atq -c "SELECT count(*)=1 FROM remote_job_intents WHERE operation_digest=repeat('f',64) AND state='claimed' AND finished_at IS NULL")" == t ]]
[[ "$("${qa[@]}" -Atq -c "SELECT count(*)=1 FROM remote_job_intent_events WHERE event='unknown'")" == t ]]
# Run all routines again under the actual restricted login. A second run
# cannot manufacture another audit event or delete fresh retained rows.
for routine in prune_sessions prune_credentials prune_observations prune_google_logins expire_read_leases; do
    [[ "$(PGPASSWORD="${passwords[roxi_qa_scheduler]}" "$bin/psql" -XAtq -v ON_ERROR_STOP=1 -h 127.0.0.1 -p 55444 -U roxi_qa_scheduler -d "$db" -c "SELECT public.roxi_qa_$routine()")" == 0 ]]
done
echo 'PASS: expired credential/enrollment/observation/Google records pruned; fresh and approved/consumed records retained'
# An otherwise eligible old credential must not cascade-delete an open
# session. Close the stale session first, then allow the original retention.
"${qa[@]}" -q <<'SQL'
WITH old AS (
 INSERT INTO device_credentials(organization_id,device_id,token_digest,expires_at,revoked_at)
 SELECT organization_id,id,repeat('e',64),clock_timestamp()-interval '8 days',clock_timestamp()-interval '8 days' FROM devices
 RETURNING id,organization_id,device_id
)
INSERT INTO device_sessions(organization_id,device_id,credential_id,generation)
SELECT organization_id,device_id,id,99 FROM old;
SQL
maintenance() {
    PGPASSWORD="${passwords[roxi_qa_scheduler]}" "$bin/psql" -XAtq -v ON_ERROR_STOP=1 -h 127.0.0.1 -p 55444 -U roxi_qa_scheduler -d "$db" -c "SELECT public.roxi_qa_$1()"
}
[[ "$(maintenance prune_credentials)" == 0 ]]
[[ "$("${qa[@]}" -Atq -c "SELECT count(*)=1 FROM device_sessions WHERE generation=99 AND closed_at IS NULL")" == t ]]
"${qa[@]}" -q -c "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '90 seconds' WHERE generation=99"
[[ "$(maintenance prune_sessions)" == 1 ]]
[[ "$(maintenance prune_credentials)" == 1 ]]
[[ "$("${qa[@]}" -Atq -c "SELECT count(*)=0 FROM device_sessions WHERE generation=99")" == t ]]
echo 'PASS: old credential retained while session open, retired only after stale session closes'
# A real owner request revokes the enrolled profile and its credential.
# A new live session proves that the DB trigger closes it under the Web role.
"${qa[@]}" -q -c "UPDATE devices SET connection_generation=2; INSERT INTO device_sessions(organization_id,device_id,credential_id,generation) SELECT organization_id,device_id,id,2 FROM device_credentials WHERE revoked_at IS NULL"
"${qa[@]}" -Atq -c 'SELECT id FROM devices' > "$tmp/revoke-device-id"
python3 tests/fixtures/restricted-application-client.py "$tmp" --revoke-fixture-device
[[ "$("${qa[@]}" -Atq -c "SELECT (SELECT count(*) FROM agent_profiles WHERE revoked_at IS NOT NULL)=1 AND (SELECT count(*) FROM devices WHERE revoked_at IS NOT NULL AND connection_generation=3)=1 AND (SELECT count(*) FROM device_credentials WHERE revoked_at IS NULL)=0 AND (SELECT count(*) FROM device_sessions WHERE generation=2 AND close_reason='credential_revoked')=1 AND (SELECT count(*) FROM device_auth_challenges WHERE nonce=repeat('b',64) AND consumed_at IS NOT NULL)=1")" == t ]]
echo 'PASS: actual Web device/profile revocation, challenge consumption, credential revocation and active session close under restricted column grants'
echo 'PASS: four separate application roles and native queue/maintenance execution'
# Stop both listeners before disabling credentials. Rollback must preserve
# committed job, audit and quota state byte-for-byte.
if [[ "$container_mode" == 1 ]]; then
    stage_container_stop roxi_qa_worker
    stage_container_stop roxi_qa_scheduler
fi
stop_services
digest_sql="SELECT md5(coalesce((SELECT string_agg(to_jsonb(j)::text,E'\\n' ORDER BY id) FROM remote_job_intents j),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(e)::text,E'\\n' ORDER BY seq) FROM remote_job_intent_events e),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(q)::text,E'\\n' ORDER BY organization_id,actor_id) FROM request_quota_policies q),''))"
before=$("${qa[@]}" -Atq -c "$digest_sql")
for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
    "${base[@]}" -d postgres -q -c "ALTER ROLE $role NOLOGIN"
done
"${qa[@]}" -f deploy/sql/restricted-application-staging-revoke-qa.sql >/dev/null
[[ "$("${qa[@]}" -Atq -c "$digest_sql")" == "$before" ]]
for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
    if PGPASSWORD="${passwords[$role]}" "$bin/psql" -XAtq -h 127.0.0.1 -p 55444 -U "$role" -d "$db" -c 'SELECT 1' > /dev/null 2>&1; then
        echo "Unexpected login after rollback: $role"; exit 1
    fi
done
echo 'PASS: drained role rollback, exact job/event/quota history preserved, four retired logins denied'
