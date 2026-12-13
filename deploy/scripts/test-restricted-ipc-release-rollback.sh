#!/usr/bin/env bash
# Build the archived IPC-compatible source exactly as committed, in a
# private directory and independent Cargo cache. Never create a worktree.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
repo="$PWD"
umask 077
tmp="$(mktemp -d /tmp/roxi-ipc-release.XXXXXXXX)"
trap 'rm -rf -- "$tmp"' EXIT
commit=d0ec786
git archive "$commit" | tar -x -C "$tmp"
# This is a compatible contract only, not a schema down migration.
git diff --exit-code "$commit" -- database/migrations
(
    cd "$tmp"
    cargo build --locked --offline -j2 --config "build.build-dir=\"$tmp/build\"" --target-dir "$tmp/target" --features qa-restricted-runtime --example qa_service_runtime
)
export ROXI_QA_ARCHIVED_IPC_EXE="$tmp/target/debug/examples/qa_service_runtime"
[[ -x "$ROXI_QA_ARCHIVED_IPC_EXE" ]]
echo "Archived IPC source revision: $(git rev-parse "$commit")"
sha256sum "$ROXI_QA_ARCHIVED_IPC_EXE"
RUST_MIN_STACK=8388608 ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash "$repo/crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh" --restricted-managed mixed_ipc_drain
