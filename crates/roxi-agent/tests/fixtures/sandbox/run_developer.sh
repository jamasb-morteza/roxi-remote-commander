#!/usr/bin/env bash
# Explicit offline QA: use installed Git/Make/GCC/BusyBox and their local shared libraries.
# The freestanding test executable below targets Linux x86_64.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
[[ $(id -u) != 0 ]] || { echo 'Rootless user required'; exit 1; }
export XDG_RUNTIME_DIR="/run/user/$(id -u)"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
qa=$(mktemp -d /tmp/roxi-developer.XXXXXXXX)
image="localhost/roxi-developer-$(date +%s)-$$:fixture"
cleanup(){ podman image rm "$image" >/dev/null 2>&1 || true; rm -rf -- "$qa"; }
trap cleanup EXIT
mkdir -p "$qa/context/rootfs/bin" "$qa/context/rootfs/usr/bin" "$qa/workspace"
cp /usr/bin/busybox "$qa/context/rootfs/bin/busybox"
ln -s busybox "$qa/context/rootfs/bin/sh"
[[ $(uname -m) == x86_64 ]] || { echo 'The compiled fixture requires x86_64'; exit 1; }
for app in /usr/bin/git /usr/bin/make /usr/bin/gcc /usr/bin/as /usr/bin/ld "$(gcc -print-prog-name=cc1)" "$(gcc -print-prog-name=collect2)"; do
    mkdir -p "$qa/context/rootfs$(dirname "$app")"
    cp -L "$app" "$qa/context/rootfs$app"
    while IFS= read -r lib; do
        cp -L --parents "$lib" "$qa/context/rootfs/"
    done < <(ldd "$app" | awk '{ for(i=1;i<=NF;i++) if($i ~ /^\//) print $i }')
done
printf 'FROM scratch\nCOPY rootfs /\n' > "$qa/context/Containerfile"
podman build --pull=never --network=none --layers=false -t "$image" "$qa/context" >/dev/null
id=$(podman image inspect --format '{{.Id}}' "$image")
[[ "$id" == sha256:* ]] || id="sha256:$id"
cat > "$qa/workspace/Makefile" <<'MAKE'
.PHONY: build test fail hold
build:
	@/usr/bin/gcc -nostdlib -nostdinc -ffreestanding -static -fno-pie -no-pie -fno-stack-protector -fno-use-linker-plugin -o /build/program program.c
	@/bin/busybox cat source.txt > /build/artifact
	@/bin/busybox echo BUILD_OK
test:
	@/build/program
	@test "$$(/bin/busybox cat /build/artifact)" = "fixture payload"
	@! /bin/busybox touch /workspace/artifact
	@/bin/busybox echo TEST_OK
	@/bin/busybox echo TEST_STDERR >&2
fail:
	@exit 7
hold:
	@/bin/busybox sleep 30
MAKE
printf 'fixture payload\n' > "$qa/workspace/source.txt"
cat > "$qa/workspace/program.c" <<'C'
void _start(void) {
    const char message[] = "COMPILED_OK\n";
    __asm__ volatile ("syscall" : : "a"(1L), "D"(1L), "S"(message), "d"(sizeof(message)-1) : "rcx", "r11", "memory");
    __asm__ volatile ("syscall" : : "a"(60L), "D"(0L) : "rcx", "r11", "memory");
    __builtin_unreachable();
}
C
git -C "$qa/workspace" init -q
git -C "$qa/workspace" add Makefile source.txt program.c
git -C "$qa/workspace" -c user.name=Roxi -c user.email=qa@invalid commit -qm 'real developer fixture'
if [[ "${1:-}" == "--managed" || "${1:-}" == "--restricted-managed" ]]; then
    kind=$1
    repo=$(cd "$here/../../../../.." && pwd)
    cargo build --manifest-path "$here/../../../Cargo.toml" --locked -j 2 --bin roxi-agent
    install -m 700 "$repo/crates/roxi-agent/target/debug/roxi-agent" "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1 ROXI_QA_DEVELOPER_IMAGE="$id" ROXI_QA_DEVELOPER_ROOT="$qa/workspace"
    shift
    cd "$repo"
    if [[ "$kind" == "--restricted-managed" ]]; then
        bash deploy/scripts/test-restricted-runtime-staging.sh "$@"
        exit
    fi
    for mode in "${@:-executable_live}"; do
        export ROXI_QA_PROCESS_RECOVERY="$mode"
        bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    done
    exit
fi
ROXI_QA_DEVELOPER_IMAGE="$id" ROXI_QA_DEVELOPER_ROOT="$qa/workspace" cargo test --manifest-path "$here/../../../Cargo.toml" --locked --test developer_sandbox -j 2 -- --ignored --nocapture
