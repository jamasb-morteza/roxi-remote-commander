#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
t="$(mktemp -d)"
trap 'rm -rf -- "$t"' EXIT
builder="$ROOT/deploy/scripts/package-agent-linux.sh"
mkdir "$t/extract"
printf '#!/bin/sh\nexit 0\n' > "$t/binary"
digest="$(sha256sum "$t/binary" | cut -d' ' -f1)"
archive="$t/roxi-agent-linux-test.tar.gz"
if bash "$builder" "$t/binary" "$(printf '%064d' 0)" "$archive"; then
    echo 'Wrong source digest accepted'; exit 1
fi
test ! -e "$archive"
bash "$builder" "$t/binary" "$digest" "$archive"
test -f "$archive"
tar -xzf "$archive" -C "$t/extract"
test "$(find "$t/extract" -type f | wc -l)" = 4
(
    cd "$t/extract"
    sha256sum --strict -c SHA256SUMS
    cmp roxi-agent "$t/binary"
    test -x roxi-agent
    cmp deploy/scripts/install-agent-user.sh "$ROOT/deploy/scripts/install-agent-user.sh"
    test -x deploy/scripts/install-agent-user.sh
    cmp deploy/systemd/roxi-agent.service "$ROOT/deploy/systemd/roxi-agent.service"
)
bash "$builder" "$t/binary" "$digest" "$t/repeat.tar.gz"
cmp "$archive" "$t/repeat.tar.gz"
if bash "$builder" "$t/binary" "$digest" "$archive"; then
    echo 'Existing output replaced'; exit 1
fi
cmp "$archive" "$t/repeat.tar.gz"
echo AGENT_PACKAGE_SMOKE_OK
