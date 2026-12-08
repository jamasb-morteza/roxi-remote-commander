#!/usr/bin/env bash
set -Eeuo pipefail
umask 077

ROOT="${1:-/var/lib/roxi-transport}"
ISSUER="$ROOT/issuer"
TLS="$ROOT/tls"

[[ "$EUID" -ne 0 ]] || { echo "Run as roxi-transport, not root." >&2; exit 1; }
[[ -d "$ROOT" && ! -L "$ROOT" && -d "$ISSUER" && ! -L "$ISSUER" && -d "$TLS" && ! -L "$TLS" ]] || { echo "Run install-managed-transport.sh --prepare first." >&2; exit 1; }
[[ "$(stat -c '%u' "$ROOT")" == "$EUID" && "$(stat -c '%u' "$ISSUER")" == "$EUID" && "$(stat -c '%u' "$TLS")" == "$EUID" && "$(stat -c '%a' "$ROOT")" == "700" && "$(stat -c '%a' "$ISSUER")" == "700" && "$(stat -c '%a' "$TLS")" == "700" ]] || {
    echo "Issuer/TLS directories must belong to the current service account." >&2; exit 1;
}
for f in issuer.key issuer.csr server.key server.csr; do
    [[ ! -e "$ISSUER/$f" && ! -e "$TLS/$f" ]] || { echo "Refusing to overwrite existing key/CSR: $f" >&2; exit 1; }
done

openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$ISSUER/issuer.key"
openssl req -new -sha256 -key "$ISSUER/issuer.key" -subj "/CN=Roxi Online Device Issuer" -out "$ISSUER/issuer.csr"
openssl pkcs8 -topk8 -nocrypt -in "$ISSUER/issuer.key" -outform DER -out "$ISSUER/issuer.pkcs8"
chmod 0600 "$ISSUER/issuer.key" "$ISSUER/issuer.pkcs8" "$ISSUER/issuer.csr"

openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$TLS/server.key"
openssl req -new -sha256 -key "$TLS/server.key" -subj "/CN=Roxi Managed Transport" -out "$TLS/server.csr"
openssl pkcs8 -topk8 -nocrypt -in "$TLS/server.key" -outform DER -out "$TLS/server.pkcs8"
chmod 0600 "$TLS/server.key" "$TLS/server.pkcs8" "$TLS/server.csr"

printf 'Issuer CSR SHA-256: '
sha256sum "$ISSUER/issuer.csr"
printf 'Server CSR SHA-256: '
sha256sum "$TLS/server.csr"
printf '\nTransfer ONLY the two .csr files to the offline Root CA operator. Never transfer private keys.\n'
