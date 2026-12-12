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
    podman secret create "$stage_prefix-roxi_qa_gateway-jobs.credentials" "$root/roxi_qa_gateway/jobs.credentials" >/dev/null
    ;;
 start)
    role="${1:?}"; shift
    [[ " ${roles[*]} " == *" $role "* ]]
    stage_container_args "$role"
    # Role-specific transport mounts; no network isolation claim.
    stage_args+=(--env ROXI_QA_INTEGRATED=1)
    if [[ "$role" == roxi_qa_issuer || "$role" == roxi_qa_gateway || "$role" == roxi_qa_web || "$role" == roxi_qa_mcp ]]; then
        for file in cert.der key.der root.der; do
            stage_args+=(--secret "$stage_prefix-$role-$file,target=/private/$file,uid=100,gid=100,mode=0400")
        done
    fi
    if [[ "${ROXI_QA_INGRESS:-0}" == 1 && ( "$role" == roxi_qa_web || "$role" == roxi_qa_mcp ) ]]; then
        stage_args+=(--env ROXI_QA_INGRESS=1 --secret "$stage_prefix-$role-ingress-ca.der,target=/private/ingress-ca.der,uid=100,gid=100,mode=0400")
    fi
    if [[ "$role" == roxi_qa_gateway ]]; then
        stage_args+=(--secret "$stage_prefix-$role-jobs.credentials,target=/private/jobs.credentials,uid=100,gid=100,mode=0400")
    fi
    if [[ "$role" == roxi_qa_issuer ]]; then
        for file in issuer.der issuer.pkcs8; do
            stage_args+=(--secret "$stage_prefix-$role-$file,target=/private/$file,uid=100,gid=100,mode=0400")
        done
        stage_args+=(--tmpfs /online:rw,nosuid,nodev,noexec,size=1m,mode=1777)
        podman run -d "${stage_args[@]}" "$stage_image" /bin/sh -ec 'umask 077; mkdir /online/issuer; for f in root.der issuer.der issuer.pkcs8; do cp "/private/$f" "/online/issuer/$f"; chmod 400 "/online/issuer/$f"; done; exec /usr/local/bin/qa-service serve-transport' >/dev/null
    else
        podman run -d "${stage_args[@]}" "$stage_image" /usr/local/bin/qa-service "$@" >/dev/null
    fi
    stage_container_ready "$role"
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
    podman run -d "${args[@]}" "$stage_image" /usr/local/bin/caddy run --config /private/Caddyfile --adapter caddyfile >/dev/null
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
              roxi_qa_gateway) test -s /private/jobs.credentials; test ! -s /private/issuer.pkcs8;;
              *) test ! -s /private/jobs.credentials; test ! -s /private/issuer.pkcs8;;
            esac
        ' sh "$role"
    done
    [[ "$(printf '%s\n' "${uids[@]}" | sort -u | wc -l)" == 6 ]]
    echo 'PASS: six simultaneous isolated services; six distinct host UIDs; transport secrets scoped to intended roles'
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
 stop)
    role="${1:?}"
    [[ " ${roles[*]} " == *" $role "* ]]
    stage_container_stop "$role"
    ;;
 cleanup)
    podman rm -f "$stage_prefix-ingress" "$stage_prefix-caddy-source" >/dev/null 2>&1 || true
    for file in public.pem public.key backend-ca.pem roxi-ingress.pem roxi-ingress.key Caddyfile; do
        podman secret rm "$stage_prefix-ingress-$file" >/dev/null 2>&1 || true
    done
    for role in "${roles[@]}"; do
        podman rm -f "$stage_prefix-$role" >/dev/null 2>&1 || true
        for suffix in '' -cert.der -key.der -root.der -issuer.der -issuer.pkcs8 -jobs.credentials -ingress-ca.der; do
            podman secret rm "$stage_prefix-$role$suffix" >/dev/null 2>&1 || true
        done
    done
    podman image rm "$stage_image" >/dev/null 2>&1 || true
    ;;
 *) exit 2;;
esac
