# Shared offline image construction. The caller owns a private temporary
# directory and supplies only a previously built QA executable.
stage_image_prepare() {
    stage_context="$tmp/image"
    mkdir -p "$stage_context/rootfs/tmp/roxi-stage/resources" "$stage_context/rootfs/usr/local/bin" "$stage_context/rootfs/bin" "$stage_context/rootfs/private"
    install -m755 "$exe" "$stage_context/rootfs/usr/local/bin/qa-service"
    if [[ "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_drain ]]; then
        archived="${ROXI_QA_ARCHIVED_IPC_EXE:?}"
        [[ "$archived" =~ ^/tmp/roxi-ipc-release\.[a-zA-Z0-9]+/target/debug/examples/qa_service_runtime$ && -x "$archived" && ! -L "$archived" ]]
        [[ "$(sha256sum "$exe" | cut -d' ' -f1)" != "$(sha256sum "$archived" | cut -d' ' -f1)" ]]
        install -m755 "$archived" "$stage_context/rootfs/usr/local/bin/qa-service-archived"
        # Verify the original distinct artifact, not a relabelled current build.
        sha256sum "$exe" "$archived"
    fi
    install -m755 /usr/bin/busybox "$stage_context/rootfs/bin/busybox"
    for applet in sh id stat grep cut touch cp chmod mkdir sleep readlink awk; do ln -s busybox "$stage_context/rootfs/bin/$applet"; done
    binaries=("$exe" /usr/bin/busybox)
    if [[ "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_drain ]]; then binaries+=("$archived"); fi
    for binary in "${binaries[@]}"; do
        while IFS= read -r lib; do
            cp -L --parents "$lib" "$stage_context/rootfs/"
        done < <(ldd "$binary" 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i ~ /^\//) print $i}')
    done
    mkdir -p "$stage_context/rootfs/usr/share"
    cp -a /usr/share/zoneinfo "$stage_context/rootfs/usr/share/"
    # Strip only debug information from the disposable copy, not the build artifact.
    strip --strip-debug "$stage_context/rootfs/usr/local/bin/qa-service"
    if [[ "${ROXI_QA_PROCESS_RECOVERY:-}" == mixed_ipc_drain ]]; then
        # Both runtime copies are byte-identifiable after the same stripping.
        strip --strip-debug "$stage_context/rootfs/usr/local/bin/qa-service-archived"
        sha256sum "$stage_context/rootfs/usr/local/bin/qa-service" "$stage_context/rootfs/usr/local/bin/qa-service-archived" > "$tmp/ipc-release-sha256"
        [[ "$(awk 'NR==1{print $1}' "$tmp/ipc-release-sha256")" != "$(awk 'NR==2{print $1}' "$tmp/ipc-release-sha256")" ]]
    fi
    cp -a public "$stage_context/rootfs/tmp/roxi-stage/"
    cp -a resources/views "$stage_context/rootfs/tmp/roxi-stage/resources/"
    touch "$stage_context/rootfs/tmp/roxi-stage/stage-marker"
    touch "$stage_context/rootfs/private/"{service.credentials,cert.der,key.der}
    mkdir -p "$stage_context/rootfs/online"
    touch "$stage_context/rootfs/private/"{root.der,issuer.der,issuer.pkcs8,jobs.credentials}
    if [[ "${ROXI_QA_INGRESS:-0}" == 1 ]]; then
        install -m755 "$tmp/caddy" "$stage_context/rootfs/usr/local/bin/caddy"
        mkdir -p "$stage_context/rootfs/"{config,data}
        touch "$stage_context/rootfs/private/"{ingress-ca.der,public.pem,public.key,backend-ca.pem,roxi-ingress.pem,roxi-ingress.key,Caddyfile}
    fi
    if [[ "${ROXI_QA_NETWORK:-0}" == 1 ]]; then
        install -m755 /usr/bin/socat "$stage_context/rootfs/usr/local/bin/socat"
        while IFS= read -r lib; do
            cp -L --parents "$lib" "$stage_context/rootfs/"
        done < <(ldd /usr/bin/socat | awk '{for(i=1;i<=NF;i++) if($i ~ /^\//) print $i}')
        install -m755 deploy/scripts/qa-network-entrypoint.sh "$stage_context/rootfs/usr/local/bin/qa-network-entrypoint"
        mkdir -p "$stage_context/rootfs/links/"{db,in,web,mcp}
    fi
    if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 ]]; then
        mkdir -p "$stage_context/rootfs/links/authority"
        touch "$stage_context/rootfs/private/"{ipc-ca.der,ipc-cert.der,ipc-key.der,ipc-peer.der}
    fi
    # All runtime files are immutable and contain no secret.
    chmod -R a+rX "$stage_context/rootfs"
    printf 'FROM scratch\nCOPY rootfs /\n' > "$stage_context/Containerfile"
    podman build --pull=never --network=none --layers=false -t "$stage_image" "$stage_context" >/dev/null
}

# Sourced only by the disposable application staging harness.
# No host project, runtime socket, host credentials or owner DB secret is mounted.
stage_container_prepare() {
    stage_image="localhost/roxi-application-stage-$$:fixture"
    stage_prefix="roxi-app-qa-$$"
    stage_image_prepare
    for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
        podman secret create "$stage_prefix-$role" "$tmp/$role.credentials" >/dev/null
    done
    podman secret create "$stage_prefix-cert" "$tmp/cert.der" >/dev/null
    podman secret create "$stage_prefix-key" "$tmp/key.der" >/dev/null
}
stage_container_cleanup() {
    [[ -n "${stage_prefix:-}" ]] || return 0
    for role in roxi_qa_web roxi_qa_mcp roxi_qa_worker roxi_qa_scheduler; do
        podman rm -f "$stage_prefix-$role" >/dev/null 2>&1 || true
        podman secret rm "$stage_prefix-$role" >/dev/null 2>&1 || true
    done
    podman secret rm "$stage_prefix-cert" "$stage_prefix-key" >/dev/null 2>&1 || true
    podman image rm "$stage_image" >/dev/null 2>&1 || true
}
stage_container_args() {
    local role=$1
    # Deliberate host loopback transport for this exact QA DB guard.
    # User/PID/IPC/mount isolation is real; network isolation is NOT claimed.
    stage_args=(--name "$stage_prefix-$role" --pull=never --network=host
        --userns=auto:size=1024 --user 100:100 --pid=private --ipc=private
        --cap-drop=ALL --security-opt=no-new-privileges
        --read-only --read-only-tmpfs=false
        --tmpfs /run:rw,nosuid,nodev,noexec,size=4m,mode=0755
        --memory=384m --memory-swap=384m --cpus=1 --pids-limit=96
        --http-proxy=false --unsetenv-all
        --env PATH=/bin:/usr/local/bin --env HOME=/tmp/roxi-stage
        --env LANG=C.UTF-8 --env ROXI_QA_RESTRICTED_RUNTIME=1
        --env ROXI_QA_SERVICE_ROOT=/tmp/roxi-stage --env ROXI_QA_CONTAINER=1
        --env ROXI_QA_SERVICE_ROLE="$role"
        --env ROXI_QA_SERVICE_CREDENTIAL_FILE=/private/service.credentials
        --secret "$stage_prefix-$role,target=/private/service.credentials,uid=100,gid=100,mode=0400"
        --workdir /tmp/roxi-stage)
    if [[ "${ROXI_QA_COMBINED:-0}" != 1 && ( "$role" == roxi_qa_web || "$role" == roxi_qa_mcp ) ]]; then
        stage_args+=(--secret "$stage_prefix-cert,target=/private/cert.der,uid=100,gid=100,mode=0400"
            --secret "$stage_prefix-key,target=/private/key.der,uid=100,gid=100,mode=0400")
    fi
}
stage_container_run() {
    local role=$1; shift
    podman exec "$stage_prefix-$role" /usr/local/bin/qa-service "$@"
}
stage_container_start() {
    local role=$1; shift
    stage_container_args "$role"
    podman run -d "${stage_args[@]}" "$stage_image" /usr/local/bin/qa-service "$@" >/dev/null
}
stage_container_stop() {
    local role=$1
    podman stop -t 8 "$stage_prefix-$role" >/dev/null
    if [[ "$role" == roxi_qa_web || "$role" == roxi_qa_mcp || "$role" == roxi_qa_issuer || "$role" == roxi_qa_gateway || "$role" == roxi_operational_transport ]]; then
        [[ "$(podman inspect --format '{{.State.ExitCode}}' "$stage_prefix-$role")" == 0 ]]
        podman logs "$stage_prefix-$role" 2>&1 | grep "QA SERVICE STOPPED $role"
    fi
    podman rm "$stage_prefix-$role" >/dev/null
}
stage_container_ready() {
    local role=$1
    for _ in {1..100}; do
        if podman logs "$stage_prefix-$role" >"$tmp/$role.log" 2>&1 && grep -Eq 'QA (SERVICE|CLI) READY' "$tmp/$role.log"; then
            grep -E 'QA (SERVICE|CLI) READY' "$tmp/$role.log"
            return 0
        fi
        sleep .1
    done
    tail -n 25 "$tmp/$role.log"
    return 1
}
stage_container_assert() {
    local role=$1 pid uid
    pid=$(podman inspect --format '{{.State.Pid}}' "$stage_prefix-$role")
    uid=$(awk '/^Uid:/{print $2}' "/proc/$pid/status")
    [[ "$uid" =~ ^[0-9]+$ && "$uid" != "$(id -u)" && "$uid" != 0 ]]
    # Confirm effective cgroup ceilings on the actual service process.
    local cg
    cg=$(awk -F: '$1=="0"{print $3}' "/proc/$pid/cgroup")
    [[ "$(cat "/sys/fs/cgroup$cg/memory.max")" == 402653184 ]]
    [[ "$(cat "/sys/fs/cgroup$cg/memory.swap.max")" == 0 ]]
    [[ "$(cat "/sys/fs/cgroup$cg/pids.max")" == 96 ]]
    read -r quota period < "/sys/fs/cgroup$cg/cpu.max"
    [[ "$quota" == "$period" ]]
    podman exec "$stage_prefix-$role" /bin/busybox sh -ec '
        test "$(id -u)" = 100
        test -r /private/service.credentials
        test "$(stat -c %a /private/service.credentials)" = 400
        test ! -e /run/podman/podman.sock
        test ! -e /opt/roxi-remote-commander
        test ! -e /private/roxi_test
        test "$(grep "^NoNewPrivs:" /proc/self/status | cut -f2)" = 1
        test "$(grep "^CapEff:" /proc/self/status | cut -f2)" = 0000000000000000
        ! touch /tmp/roxi-stage/forbidden 2>/dev/null
    '
    # No credential data is printed. The host UID is independently checked.
    printf 'PASS: %s isolated host UID %s, read-only root, no capabilities, enforced CPU/memory/PID limits\n' "$role" "$uid"
    stage_uid=$uid
}
