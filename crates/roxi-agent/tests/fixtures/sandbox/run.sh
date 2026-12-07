#!/usr/bin/env bash
# Explicit local QA only. No downloaded image, network, host service change or arbitrary command.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
if [[ $(id -u) == 0 ]]; then echo 'Rootless user required' >&2; exit 1; fi
qa=$(mktemp -d /tmp/roxi-sandbox-probe.XXXXXX)
name="localhost/roxi-qa-sandbox-$(date +%s)-$$:fixture"
cleanup(){ podman image rm "$name" >/dev/null 2>&1 || true; rm -rf -- "$qa"; }
trap cleanup EXIT
mkdir "$qa/image" "$qa/workspace"
printf 'visible fixture\n' > "$qa/workspace/visible.txt"
printf 'private fixture\n' > "$qa/private.txt"
rustc --edition=2024 -C opt-level=s -C strip=symbols -C target-feature=+crt-static "$here/probe.rs" -o "$qa/image/probe"
printf 'FROM scratch\nCOPY probe /probe\nENTRYPOINT ["/probe"]\n' > "$qa/image/Containerfile"
podman build --pull=never --network=none --layers=false --tag "$name" "$qa/image"
podman run --pull=never --rm --network=none --read-only --cap-drop=all --security-opt=no-new-privileges --pids-limit=16 --memory=64m --memory-swap=64m --cpus=0.2 --volume "$qa/workspace:/workspace:ro" --tmpfs /tmp:rw,noexec,nosuid,nodev,size=8m "$name"
test ! -e "$qa/workspace/blocked.txt"
printf 'PASS host fixture unchanged\n'
