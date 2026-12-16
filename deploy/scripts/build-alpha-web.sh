#!/usr/bin/env bash
set -Eeuo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
root="$PWD"
output="${1:-$root/storage/local/alpha-web-build}"
[[ "$output" = "$root/storage/local/"* && "$output" != "$root/storage/local/" && "$output" != *'/../'* && "$output" != */.. && ! -L "$output" ]] || { echo "Use a dedicated path under storage/local/." >&2; exit 1; }
mkdir -p "$output/public/downloads" "$output/resources"
npm run types:check
npm run build -- --outDir "$output/public/build" --emptyOutDir
cargo build --release --locked --features local-mcp-oauth -j 2
cargo build --release --locked --manifest-path crates/roxi-agent/Cargo.toml --bin roxi-agent -j 2
install -m 0755 target/release/roxi-remote-commander "$output/roxi-remote-commander"
install -m 0644 public/favicon.ico "$output/public/favicon.ico"
install -m 0644 public/favicon.png "$output/public/favicon.png"
install -m 0644 public/apple-touch-icon.png "$output/public/apple-touch-icon.png"
install -m 0644 crates/roxi-agent/target/release/roxi-agent "$output/public/downloads/roxicommander-linux-x86_64"
(cd "$output/public/downloads" && sha256sum roxicommander-linux-x86_64 > roxicommander-linux-x86_64.sha256)
cp -R resources/views "$output/resources/"
test -s "$output/public/build/manifest.json"
(cd "$output" && { printf '%s\0' roxi-remote-commander; find public resources -type f -print0; } | sort -z | xargs -0 sha256sum > SHA256SUMS && sha256sum --strict -c SHA256SUMS >/dev/null)
echo "Alpha web artifact: $output"
