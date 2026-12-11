#!/usr/bin/env bash
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
repo="$PWD"
umask 077
tmp="$(mktemp -d /tmp/roxi-legacy-agent.XXXXXXXX)"
trap 'rm -rf -- "$tmp"' EXIT
commit=8e03e4a
git archive "$commit" crates/roxi-agent | tar -x -C "$tmp"
cargo build --locked --manifest-path "$tmp/crates/roxi-agent/Cargo.toml" -j 2 --bin roxi-agent
export ROXI_QA_LEGACY_AGENT_BINARY="$tmp/crates/roxi-agent/target/debug/roxi-agent"
[[ -x "$ROXI_QA_LEGACY_AGENT_BINARY" ]]
echo "Archived Agent source revision: $(git rev-parse "$commit")"
bash "$repo/crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh" --restricted-managed executable_legacy
