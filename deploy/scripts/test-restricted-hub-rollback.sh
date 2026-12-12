#!/usr/bin/env bash
# Build the archived release exactly as committed. No checkout or worktree.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
repo="$PWD"
umask 077
tmp="$(mktemp -d /tmp/roxi-legacy-hub.XXXXXXXX)"
trap 'rm -rf -- "$tmp"' EXIT
commit=b80c16d
git archive "$commit" | tar -x -C "$tmp"
(
    cd "$tmp"
    cargo build --locked --offline -j2 --config "build.build-dir=\"$tmp/build\"" --target-dir "$tmp/target" --features qa-restricted-runtime --example qa_service_runtime
)
export ROXI_QA_PREVIOUS_HUB="$tmp/target/debug/examples/qa_service_runtime"
[[ -x "$ROXI_QA_PREVIOUS_HUB" ]]
echo "Archived Hub source revision: $(git rev-parse "$commit")"
sha256sum "$ROXI_QA_PREVIOUS_HUB" | cut -d' ' -f1
ROXI_QA_CONTAINER_MODE=0 bash "$repo/deploy/scripts/test-restricted-application-staging.sh"
