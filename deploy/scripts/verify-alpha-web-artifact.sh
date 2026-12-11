#!/usr/bin/env bash
# Validate the complete Alpha web artifact without interpreting manifest paths.
set -euo pipefail
export LC_ALL=C
fail(){ printf 'Alpha web artifact: %s\n' "$*" >&2; exit 1; }
[[ $# = 1 && -d "$1" && ! -L "$1" ]] || fail "Pass an artifact directory."
cd -- "$1"
shopt -s dotglob nullglob
for entry in *; do
    case "$entry" in
        SHA256SUMS|roxi-remote-commander|public|resources) ;;
        *) fail "Unexpected top-level entry." ;;
    esac
done
unexpected="$(find . ! -type d ! -type f -print -quit)"
[[ -z "$unexpected" ]] || fail "Contains a non-regular entry."
[[ -f SHA256SUMS && -f roxi-remote-commander && -x roxi-remote-commander && -f public/build/manifest.json && -f resources/views/app.html ]] ||
    fail "Missing required file."
actual="$( { printf '%s\0' roxi-remote-commander; find public resources -type f -print0; } |
    xargs -0 sha256sum -- | sort )"
expected="$(sort -- SHA256SUMS)"
[[ "$expected" = "$actual" ]] || fail "Checksums do not match the complete artifact."
