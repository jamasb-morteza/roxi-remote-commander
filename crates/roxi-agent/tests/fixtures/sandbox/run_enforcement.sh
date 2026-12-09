#!/usr/bin/env bash
# Explicit local QA; builds only a tiny static native fixture, with no pulls.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
[[ $(id -u) != 0 ]] || { echo 'Rootless user required'; exit 1; }
export XDG_RUNTIME_DIR="/run/user/$(id -u)"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
qa=$(mktemp -d /tmp/roxi-enforcement.XXXXXXXX)
image="localhost/roxi-enforcement-$(date +%s)-$$:fixture"
cleanup(){ podman image rm "$image" >/dev/null 2>&1 || true; rm -rf -- "$qa"; }
trap cleanup EXIT
rustc --edition=2024 -C opt-level=s -C strip=symbols -C target-feature=+crt-static "$here/enforcement_probe.rs" -o "$qa/probe"
printf 'FROM scratch\nCOPY probe /probe\nENTRYPOINT ["/probe"]\n' > "$qa/Containerfile"
podman build --pull=never --network=none --layers=false -t "$image" "$qa" >/dev/null
id=$(podman image inspect --format '{{.Id}}' "$image")
[[ "$id" == sha256:* ]] || id="sha256:$id"
ROXI_QA_SANDBOX_IMAGE="$id" cargo test --manifest-path "$here/../../../Cargo.toml" --locked --test sandbox_runtime -j 2 -- --ignored --nocapture
