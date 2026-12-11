#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
verify="$ROOT/deploy/scripts/verify-alpha-web-artifact.sh"
t="$(mktemp -d)"
trap 'rm -rf -- "$t"' EXIT
artifact="$t/artifact"
mkdir -p "$artifact/public/build" "$artifact/resources/views"
printf '#!/bin/sh\nexit 0\n' > "$artifact/roxi-remote-commander"
chmod +x "$artifact/roxi-remote-commander"
printf '{}\n' > "$artifact/public/build/manifest.json"
printf '<!doctype html>\n' > "$artifact/resources/views/app.html"
printf 'asset\n' > "$artifact/public/build/frontend.js"
(
    cd -- "$artifact"
    sha256sum roxi-remote-commander public/build/* resources/views/* > SHA256SUMS
)
cp -- "$artifact/SHA256SUMS" "$t/expected"
bash "$verify" "$artifact"

denied() {
    if bash "$verify" "$artifact"; then echo "Accepted: $1" >&2; exit 1; fi
}
sed -i '/frontend.js$/d' "$artifact/SHA256SUMS"
denied 'incomplete checksums'
cp -- "$t/expected" "$artifact/SHA256SUMS"
printf 'unexpected\n' > "$artifact/public/build/extra"
denied 'unlisted asset'
rm -- "$artifact/public/build/extra"
ln -s -- frontend.js "$artifact/public/build/linked.js"
denied 'non-regular asset entry'
rm -- "$artifact/public/build/linked.js"
printf 'corrupt\n' >> "$artifact/public/build/frontend.js"
denied 'changed asset'
echo ALPHA_WEB_ARTIFACT_SMOKE_OK
