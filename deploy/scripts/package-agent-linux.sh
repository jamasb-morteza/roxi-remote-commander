#!/usr/bin/env bash
# Package a reviewed Linux agent without installing or starting anything.
set -euo pipefail
umask 077
export LC_ALL=C
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fail(){ printf 'Agent package: %s\n' "$*" >&2; exit 1; }
[[ $# = 3 ]] || fail "Usage: $0 REVIEWED_BINARY SHA256 OUTPUT.tar.gz"
source_bin="$1"; expected="$2"; archive="$3"
[[ -f "$source_bin" && ! -L "$source_bin" && "$expected" =~ ^[a-fA-F0-9]{64}$ ]] ||
    fail "Supply a regular reviewed binary and its trusted SHA-256."
[[ "$archive" = *.tar.gz && ! -e "$archive" && ! -L "$archive" ]] ||
    fail "Output must be a new .tar.gz file."
staging="$(mktemp -d -- "$(cd -- "$(dirname -- "$archive")" && pwd -P)/.roxi-agent-package.XXXXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
bundle="$staging/bundle"
mkdir -p "$bundle/deploy/scripts" "$bundle/deploy/systemd"
install -m 0755 -- "$source_bin" "$bundle/roxi-agent"
[[ "$(sha256sum < "$bundle/roxi-agent" | cut -d' ' -f1)" = "${expected,,}" ]] ||
    fail "Staged binary checksum mismatch."
install -m 0755 "$ROOT/deploy/scripts/install-agent-user.sh" "$bundle/deploy/scripts/"
install -m 0644 "$ROOT/deploy/systemd/roxi-agent.service" "$bundle/deploy/systemd/"
files=(roxi-agent deploy/scripts/install-agent-user.sh deploy/systemd/roxi-agent.service)
(
    cd -- "$bundle"
    sha256sum -- "${files[@]}" > SHA256SUMS
    tar --format=gnu --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - SHA256SUMS "${files[@]}" |
        gzip -n > "$staging/archive.tar.gz"
)
ln -T -- "$staging/archive.tar.gz" "$archive" || fail "Cannot publish a new output file."
sha256sum -- "$archive"
