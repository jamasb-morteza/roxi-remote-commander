#!/usr/bin/env bash
# Prepare a replacement server key/CSR without touching the currently active identity.
set -Eeuo pipefail
umask 077

ROOT="${1:-/var/lib/roxi-transport}"
TLS="$ROOT/tls"
[[ "$EUID" -ne 0 ]] || { echo "Run as roxi-transport, not root." >&2; exit 1; }
[[ -d "$ROOT" && ! -L "$ROOT" && -d "$TLS" && ! -L "$TLS" ]] || { echo "Transport TLS directory is missing or unsafe." >&2; exit 1; }
[[ "$(stat -c '%u' "$ROOT")" == "$EUID" && "$(stat -c '%a' "$ROOT")" == "700" && "$(stat -c '%u' "$TLS")" == "$EUID" && "$(stat -c '%a' "$TLS")" == "700" ]] || {
    echo "TLS directory must be service-owned mode 0700." >&2; exit 1;
}
for f in server-next.key server-next.csr server-next.pkcs8; do
    [[ ! -e "$TLS/$f" ]] || { echo "Refusing to overwrite pending rotation artifact: $f" >&2; exit 1; }
done

openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$TLS/server-next.key"
openssl req -new -sha256 -key "$TLS/server-next.key" -subj "/CN=Roxi Managed Transport" -out "$TLS/server-next.csr"
openssl pkcs8 -topk8 -nocrypt -in "$TLS/server-next.key" -outform DER -out "$TLS/server-next.pkcs8"
chmod 0600 "$TLS/server-next.key" "$TLS/server-next.csr" "$TLS/server-next.pkcs8"
printf 'Replacement server CSR SHA-256: '
sha256sum "$TLS/server-next.csr"
echo "Transfer only server-next.csr to the offline Root CA. The active server identity is unchanged."
