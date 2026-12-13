#!/usr/bin/env bash
# Disposable combined stage. Never source production service configuration.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ "$(id -u)" != 0 && "${ROXI_QA_INTEGRATED:-}" == 1 && "${ROXI_QA_COMBINED:-}" == 1 ]]
root="${ROXI_QA_INTEGRATED_ROOT:?}"
[[ "$root" =~ ^/tmp/roxi-runtime-staging\.[a-zA-Z0-9]+/services$ && -d "$root" && ! -L "$root" ]]
tmp="${root%/services}"
[[ "$(stat -c '%u:%a' "$tmp")" == "$(id -u):700" ]]
stage_prefix="roxi-combined-$(basename "$tmp" | cut -d. -f2 | tr '[:upper:]' '[:lower:]')"
stage_image="localhost/$stage_prefix:fixture"
roles=(roxi_qa_issuer roxi_qa_gateway roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler)
if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 ]]; then
    [[ "${ROXI_QA_NETWORK:-0}" == 1 ]]
    roles+=(roxi_operational_transport)
fi
source deploy/scripts/restricted-application-container-qa.sh
action="${1:?}"; shift
case "$action" in
 prepare)
    exe="${ROXI_QA_INTEGRATED_EXE:?}"
    [[ "$exe" == "$PWD/target/debug/examples/qa_service_runtime" || "$exe" == */debug/examples/qa_service_runtime ]]
    if [[ "${ROXI_QA_INGRESS:-0}" == 1 ]]; then
        # Explicitly pin the pre-existing local Caddy artifact; no pulls.
        caddy_image=sha256:0b71c6f307d7b59fa9239f25f9d1f3af3eef4b53134f29c9d14ac8c3ce4306bd
        podman create --name "$stage_prefix-caddy-source" --pull=never --network=none --entrypoint /usr/bin/caddy "$caddy_image" version >/dev/null
        podman cp "$stage_prefix-caddy-source:/usr/bin/caddy" "$tmp/caddy"
        podman rm "$stage_prefix-caddy-source" >/dev/null
        chmod 700 "$tmp/caddy"
        for file in public.pem public.key backend-ca.pem roxi-ingress.pem roxi-ingress.key; do
            podman secret create "$stage_prefix-ingress-$file" "$root/ingress/$file" >/dev/null
        done
        podman secret create "$stage_prefix-ingress-Caddyfile" deploy/scripts/qa-ingress.Caddyfile >/dev/null
        for role in roxi_qa_web roxi_qa_mcp; do
            podman secret create "$stage_prefix-$role-ingress-ca.der" "$root/$role/ingress-ca.der" >/dev/null
        done
    fi
    stage_image_prepare
    for role in "${roles[@]}"; do
        dir="$root/$role"
        podman secret create "$stage_prefix-$role" "$dir/service.credentials" >/dev/null
        if [[ "$role" == roxi_qa_issuer || "$role" == roxi_qa_gateway || "$role" == roxi_qa_web || "$role" == roxi_qa_mcp ]]; then
            for file in cert.der key.der root.der; do
                podman secret create "$stage_prefix-$role-$file" "$dir/$file" >/dev/null
            done
        fi
    done
    for file in issuer.der issuer.pkcs8; do
        podman secret create "$stage_prefix-roxi_qa_issuer-$file" "$root/roxi_qa_issuer/online/$file" >/dev/null
    done
    if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 ]]; then
        mkdir -m 777 "$root/links/authority"
        for role in roxi_qa_gateway roxi_operational_transport; do
            for file in ipc-ca.der ipc-cert.der ipc-key.der ipc-peer.der; do
                podman secret create "$stage_prefix-$role-$file" "$root/$role/$file" >/dev/null
            done
        done
    else
        podman secret create "$stage_prefix-roxi_qa_gateway-jobs.credentials" "$root/roxi_qa_gateway/jobs.credentials" >/dev/null
    fi
    ;;
 start)
    role="${1:?}"; shift
    [[ " ${roles[*]} " == *" $role "* ]]
    stage_container_args "$role"
    executable=/usr/local/bin/qa-service
    if [[ "${ROXI_QA_SELECTED_RELEASE:-current}" == archived ]]; then
        [[ "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_drain && ( "$role" == roxi_qa_gateway || "$role" == roxi_operational_transport ) ]]
        executable=/usr/local/bin/qa-service-archived
    else
        [[ "${ROXI_QA_SELECTED_RELEASE:-current}" == current ]]
    fi
    # Role-specific transport mounts; no network isolation claim.
    stage_args+=(--env ROXI_QA_INTEGRATED=1)
    entry=()
    if [[ "${ROXI_QA_NETWORK:-0}" == 1 ]]; then
        for i in "${!stage_args[@]}"; do
            if [[ "${stage_args[$i]}" == --network=host ]]; then stage_args[$i]=--network=none; fi
        done
        stage_args+=(--volume "$root/links/db:/links/db:ro")
        case "$role" in
            roxi_qa_issuer|roxi_qa_gateway|roxi_qa_web|roxi_qa_mcp)
                stage_args+=(--volume "$root/links/$role:/links/in:rw");;
        esac
        entry=(/usr/local/bin/qa-network-entrypoint "$role")
    fi
    if [[ "$role" == roxi_qa_issuer || "$role" == roxi_qa_gateway || "$role" == roxi_qa_web || "$role" == roxi_qa_mcp ]]; then
        for file in cert.der key.der root.der; do
            stage_args+=(--secret "$stage_prefix-$role-$file,target=/private/$file,uid=100,gid=100,mode=0400")
        done
    fi
    if [[ "${ROXI_QA_INGRESS:-0}" == 1 && ( "$role" == roxi_qa_web || "$role" == roxi_qa_mcp ) ]]; then
        stage_args+=(--env ROXI_QA_INGRESS=1 --secret "$stage_prefix-$role-ingress-ca.der,target=/private/ingress-ca.der,uid=100,gid=100,mode=0400")
    fi
    if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 && ( "$role" == roxi_qa_gateway || "$role" == roxi_operational_transport ) ]]; then
        stage_args+=(--env ROXI_QA_JOB_IPC=1)
        mode=ro
        [[ "$role" != roxi_operational_transport ]] || mode=rw
        stage_args+=(--volume "$root/links/authority:/links/authority:$mode")
        if [[ "$role" == roxi_operational_transport && ( "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_ack || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_output || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_executable || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_files ) ]]; then
            stage_args+=(--env ROXI_QA_IPC_FAULTS=1)
        fi
        for file in ipc-ca.der ipc-cert.der ipc-key.der ipc-peer.der; do
            stage_args+=(--secret "$stage_prefix-$role-$file,target=/private/$file,uid=100,gid=100,mode=0400")
        done
    elif [[ "$role" == roxi_qa_gateway ]]; then
        stage_args+=(--secret "$stage_prefix-$role-jobs.credentials,target=/private/jobs.credentials,uid=100,gid=100,mode=0400")
    fi
    if [[ "$role" == roxi_qa_issuer ]]; then
        for file in issuer.der issuer.pkcs8; do
            stage_args+=(--secret "$stage_prefix-$role-$file,target=/private/$file,uid=100,gid=100,mode=0400")
        done
        stage_args+=(--tmpfs /online:rw,nosuid,nodev,noexec,size=1m,mode=1777)
        podman run -d "${stage_args[@]}" "$stage_image" "${entry[@]}" /bin/sh -ec 'umask 077; mkdir /online/issuer; for f in root.der issuer.der issuer.pkcs8; do cp "/private/$f" "/online/issuer/$f"; chmod 400 "/online/issuer/$f"; done; exec /usr/local/bin/qa-service serve-transport' >/dev/null
    else
        podman run -d "${stage_args[@]}" "$stage_image" "${entry[@]}" "$executable" "$@" >/dev/null
    fi
    stage_container_ready "$role"
    if [[ "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_drain && ( "$role" == roxi_qa_gateway || "$role" == roxi_operational_transport ) ]]; then
        line=1
        [[ "$executable" != /usr/local/bin/qa-service-archived ]] || line=2
        expected=$(awk -v n="$line" 'NR==n{print $1}' "$tmp/ipc-release-sha256")
        actual=$(podman exec "$stage_prefix-$role" /bin/busybox sha256sum /proc/1/exe | cut -d' ' -f1)
        [[ -n "$expected" && "$actual" == "$expected" ]]
        echo "PASS: $role running ${ROXI_QA_SELECTED_RELEASE:-current} binary SHA256 $actual"
    fi
    ;;
 switch-release)
    [[ "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_drain && "${ROXI_QA_JOB_IPC:-0}" == 1 ]]
    role="${1:?}"; release="${2:?}"
    [[ "$role" == roxi_qa_gateway || "$role" == roxi_operational_transport ]]
    [[ "$release" == current || "$release" == archived ]]
    # Only the trusted host operator receives this disposable owner secret.
    # Refuse even a direct switch invocation unless admission is fenced
    # and every committed claim is settled. No owner secret enters a service.
    [[ "${ROXI_QA_OWNER_URL:-}" =~ ^postgres://roxi_test:([a-f0-9]{48})@127\.0\.0\.1:55440/roxi_remote_commander_operational_qa$ ]]
    ready=$(PGPASSWORD="${BASH_REMATCH[1]}" psql -XAtq -v ON_ERROR_STOP=1 -h 127.0.0.1 -p 55440 -U roxi_test -d roxi_remote_commander_operational_qa -c "SELECT current_user='roxi_test' AND current_database()='roxi_remote_commander_operational_qa' AND inet_server_port()=55440 AND NOT accepting AND NOT EXISTS(SELECT 1 FROM public.remote_job_intents WHERE state='claimed') FROM roxi_qa_drain.admission WHERE singleton")
    if [[ "$ready" != t ]]; then
        echo 'QA release switch refused: admission open or active claims remain'
        exit 75
    fi
    stage_container_stop "$role"
    if [[ "$role" == roxi_qa_gateway ]]; then socket="$root/links/$role/in.sock"; arg=serve-transport
    else socket="$root/links/authority/authority.sock"; arg=serve-job-authority; fi
    if [[ -e "$socket" ]]; then [[ -S "$socket" && ! -L "$socket" ]]; rm -- "$socket"; fi
    ROXI_QA_SELECTED_RELEASE="$release" bash "$0" start "$role" "$arg"
    ;;
 ingress-start)
    [[ "${ROXI_QA_INGRESS:-0}" == 1 ]]
    args=(--name "$stage_prefix-ingress" --pull=never --network=host --userns=auto:size=1024 --user 100:100
      --pid=private --ipc=private --cap-drop=ALL --security-opt=no-new-privileges
      --read-only --read-only-tmpfs=false --memory=192m --memory-swap=192m --cpus=1 --pids-limit=64
      --tmpfs /config:rw,nosuid,nodev,noexec,size=4m,mode=1777 --tmpfs /data:rw,nosuid,nodev,noexec,size=4m,mode=1777
      --http-proxy=false --unsetenv-all --env HOME=/config --env XDG_CONFIG_HOME=/config --env XDG_DATA_HOME=/data
      --env GOMAXPROCS=1)
    for file in public.pem public.key backend-ca.pem roxi-ingress.pem roxi-ingress.key Caddyfile; do
        args+=(--secret "$stage_prefix-ingress-$file,target=/private/$file,uid=100,gid=100,mode=0400")
    done
    entry=()
    if [[ "${ROXI_QA_NETWORK:-0}" == 1 ]]; then
        for i in "${!args[@]}"; do
            if [[ "${args[$i]}" == --network=host ]]; then args[$i]=--network=none; fi
        done
        args+=(--volume "$root/links/roxi_qa_web:/links/web:ro"
            --volume "$root/links/roxi_qa_mcp:/links/mcp:ro" --volume "$root/links/ingress:/links/in:rw")
        entry=(/usr/local/bin/qa-network-entrypoint ingress)
    fi
    podman run -d "${args[@]}" "$stage_image" "${entry[@]}" /usr/local/bin/caddy run --config /private/Caddyfile --adapter caddyfile >/dev/null
    for _ in {1..100}; do
        if curl --silent --fail --noproxy '*' --cacert "$root/client-ca.pem" https://127.0.0.1:55445/login >/dev/null; then
            echo 'PASS: Caddy ingress HTTPS and authenticated Web upstream ready'
            exit 0
        fi
        sleep .1
    done
    podman logs "$stage_prefix-ingress" 2>&1 | tail -20
    exit 1
    ;;
 network-assert)
    [[ "${ROXI_QA_NETWORK:-0}" == 1 ]]
    namespaces=()
    for role in "${roles[@]}" ingress; do
        container="$stage_prefix-$role"
        [[ "$(podman inspect --format '{{.HostConfig.NetworkMode}}' "$container")" == none ]]
        ns=$(podman exec "$container" /bin/readlink /proc/self/ns/net)
        [[ "$ns" != "$(readlink /proc/self/ns/net)" ]]
        namespaces+=("$ns")
        podman exec "$container" /bin/sh -ec '
            test "$(awk -F: "NR>2 {gsub(/ /,\"\",\$1); print \$1}" /proc/net/dev)" = lo
            test "$(awk "END{print NR}" /proc/net/route)" = 1
            ! /usr/local/bin/socat -u OPEN:/dev/null TCP4:192.0.2.1:443,connect-timeout=1 2>/dev/null
            case "$1" in
                ingress) test ! -S /links/db/db.sock; test -S /links/web/in.sock; test -S /links/mcp/in.sock;;
                *) test -S /links/db/db.sock; test ! -S /links/web/in.sock; test ! -S /links/mcp/in.sock;;
            esac
        ' sh "$role"
        echo "PASS: $role network namespace $ns, loopback-only, no external route"
    done
    [[ "$(printf '%s\n' "${namespaces[@]}" | sort -u | wc -l)" == $(("${#roles[@]}"+1)) ]]
    echo "PASS: distinct network namespaces and fixed socket capabilities: ${#namespaces[@]}"
    ;;
 ingress-stop)
    podman stop -t 8 "$stage_prefix-ingress" >/dev/null
    [[ "$(podman inspect --format '{{.State.ExitCode}}' "$stage_prefix-ingress")" == 0 ]]
    podman rm "$stage_prefix-ingress" >/dev/null
    ;;
 assert)
    uids=()
    for role in "${roles[@]}"; do
        stage_container_assert "$role"
        uids+=("$stage_uid")
        podman exec "$stage_prefix-$role" /bin/sh -ec '
            case "$1" in
              roxi_qa_issuer) test -s /private/issuer.pkcs8; test -s /online/issuer/issuer.pkcs8; test "$(stat -c %a /online/issuer)" = 700; test ! -s /private/jobs.credentials;;
              roxi_qa_gateway) if test "${ROXI_QA_JOB_IPC:-0}" = 1; then test ! -s /private/jobs.credentials; test -S /links/authority/authority.sock; test -s /private/ipc-key.der; else test -s /private/jobs.credentials; fi; test ! -s /private/issuer.pkcs8;;
              roxi_operational_transport) test ! -s /private/jobs.credentials; test ! -s /private/issuer.pkcs8; test -s /private/ipc-key.der; test -S /links/authority/authority.sock; test ! -s /private/key.der;;
              *) test ! -s /private/jobs.credentials; test ! -s /private/issuer.pkcs8; test ! -s /private/ipc-key.der; test ! -S /links/authority/authority.sock;;
            esac
        ' sh "$role"
    done
    [[ "$(printf '%s\n' "${uids[@]}" | sort -u | wc -l)" == "${#roles[@]}" ]]
    echo "PASS: ${#roles[@]} simultaneous isolated services; distinct host UIDs; transport secrets scoped to intended roles"
    ;;
 exec)
    role="${1:?}"; shift
    [[ " ${roles[*]} " == *" $role "* ]]
    stage_container_run "$role" "$@"
    ;;
 logs)
    role="${1:?}"
    [[ " ${roles[*]} " == *" $role "* ]]
    podman logs "$stage_prefix-$role" 2>&1
    ;;
 authority-crash)
    [[ "${ROXI_QA_JOB_IPC:-0}" == 1 && ( "${ROXI_QA_PROCESS_RECOVERY:-}" == executable_ipc_crash || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_prepared ) ]]
    # Only the per-run disposable authority container.
    name="$stage_prefix-roxi_operational_transport"
    [[ "$(podman inspect --format '{{.State.Running}}' "$name")" == true ]]
    podman kill --signal KILL "$name" >/dev/null
    [[ "$(podman wait "$name")" == 137 ]]
    podman rm "$name" >/dev/null
    [[ -S "$root/links/authority/authority.sock" && ! -L "$root/links/authority/authority.sock" ]]
    rm -- "$root/links/authority/authority.sock"
    echo 'PASS: disposable Job Authority killed (137), stale socket retired'
    ;;
 authority-boundary-crash)
    [[ "${ROXI_QA_JOB_IPC:-0}" == 1 && ( "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_ack || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_output || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_executable || "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_files ) ]]
    [[ -f "$root/links/authority/fault-hit" && ! -L "$root/links/authority/fault-hit" ]]
    name="$stage_prefix-roxi_operational_transport"
    [[ "$(podman inspect --format '{{.State.Running}}' "$name")" == true ]]
    podman kill --signal KILL "$name" >/dev/null
    [[ "$(timeout 8s podman wait "$name")" == 137 ]]
    podman rm "$name" >/dev/null
    [[ -S "$root/links/authority/authority.sock" && ! -L "$root/links/authority/authority.sock" ]]
    rm -- "$root/links/authority/authority.sock"
    echo 'PASS: boundary-injected disposable Authority SIGKILL (137), stale socket retired'
    ;;
 stop)
    role="${1:?}"
    [[ " ${roles[*]} " == *" $role "* ]]
    stage_container_stop "$role"
    ;;
 cleanup)
    # A transient Podman failure must not silently leave a running fixture.
    cleanup_retry() {
        local attempt
        for attempt in 1 2 3; do
            if "$@" >/dev/null; then return 0; fi
            sleep .5
        done
        return 1
    }
    failed=0
    for role in ingress caddy-source "${roles[@]}"; do
        cleanup_retry podman rm -f --ignore "$stage_prefix-$role" || failed=1
    done
    # Keep secrets until every container has been removed. If removal
    # failed, report the exact run prefix for operator cleanup.
    if [[ "$failed" == 0 ]]; then
        for file in public.pem public.key backend-ca.pem roxi-ingress.pem roxi-ingress.key Caddyfile; do
            cleanup_retry podman secret rm --ignore "$stage_prefix-ingress-$file" || failed=1
        done
        for role in "${roles[@]}"; do
            for suffix in '' -cert.der -key.der -root.der -issuer.der -issuer.pkcs8 -jobs.credentials -ingress-ca.der -ipc-ca.der -ipc-cert.der -ipc-key.der -ipc-peer.der; do
                cleanup_retry podman secret rm --ignore "$stage_prefix-$role$suffix" || failed=1
            done
        done
        cleanup_retry podman image rm --ignore "$stage_image" || failed=1
    fi
    if [[ "$failed" != 0 ]]; then
        echo "QA cleanup incomplete: $stage_prefix" >&2
        exit 1
    fi
    ;;
 *) exit 2;;
esac
