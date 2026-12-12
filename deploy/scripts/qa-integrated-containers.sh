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
    for role in "${roles[@]}"; do
        podman rm -f "$stage_prefix-$role" >/dev/null 2>&1 || true
        for suffix in '' -cert.der -key.der -root.der -issuer.der -issuer.pkcs8 -jobs.credentials; do
            podman secret rm "$stage_prefix-$role$suffix" >/dev/null 2>&1 || true
        done
    done
    podman image rm "$stage_image" >/dev/null 2>&1 || true
    ;;
 *) exit 2;;
esac
