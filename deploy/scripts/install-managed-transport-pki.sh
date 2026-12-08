#!/usr/bin/env bash
# Install only public Root/Intermediate/server certificates. Never accepts a Root key.
set -Eeuo pipefail
umask 077

ROTATE_SERVER=0
if [[ "${1:-}" == "--rotate-server" ]]; then
    ROTATE_SERVER=1
    shift
fi
if [[ "$EUID" -ne 0 || $# -ne 3 ]]; then
    echo "Usage (as root): $0 [--rotate-server] ROOT_CERT_PEM INTERMEDIATE_CERT_PEM SERVER_CERT_PEM" >&2
    exit 2
fi
ROOT_PEM=$1
ISSUER_PEM=$2
SERVER_PEM=$3
STATE=/var/lib/roxi-transport
ENV_FILE=/etc/roxi/managed-transport.env
SERVICE_USER=roxi-transport

for f in "$ROOT_PEM" "$ISSUER_PEM" "$SERVER_PEM"; do
    [[ -f "$f" && ! -L "$f" && -s "$f" ]] || { echo "Expected regular certificate PEM: $f" >&2; exit 1; }
done
id "$SERVICE_USER" >/dev/null
[[ -d "$STATE" && ! -L "$STATE" && "$(stat -c '%a' "$STATE")" == "700" && "$(stat -c '%U:%G' "$STATE")" == "$SERVICE_USER:$SERVICE_USER" ]] || {
    echo "Transport state root must be a real 0700 service-owned directory." >&2; exit 1;
}
for dir in "$STATE/issuer" "$STATE/tls"; do
    [[ -d "$dir" && ! -L "$dir" && "$(stat -c '%a' "$dir")" == "700" && "$(stat -c '%U:%G' "$dir")" == "$SERVICE_USER:$SERVICE_USER" ]] || {
        echo "Unsafe transport PKI directory: $dir" >&2; exit 1;
    }
done
[[ -f "$ENV_FILE" && ! -L "$ENV_FILE" && "$(stat -c '%a' "$ENV_FILE")" == "640" && "$(stat -c '%U:%G' "$ENV_FILE")" == "root:$SERVICE_USER" ]] || {
    echo "Managed transport env file must be root-owned mode 0640." >&2; exit 1;
}
if systemctl is-active --quiet roxi-managed-transport.service; then
    echo "Stop roxi-managed-transport.service before replacing its PKI." >&2
    exit 1
fi
[[ ! -e "$STATE/issuer/root.key" ]] || { echo "Offline Root private key must never exist on this host." >&2; exit 1; }

SERVER_NAME=$(sed -n 's/^ROXI_MANAGED_TLS_SERVER_NAME=//p' "$ENV_FILE" | head -1)
AGENT_NAME=$(sed -n 's/^ROXI_MANAGED_AGENT_SERVER_NAME=//p' "$ENV_FILE" | head -1)
[[ "$SERVER_NAME" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ && "$SERVER_NAME" != *"example.invalid"* ]] || { echo "Configure issuer DNS name first." >&2; exit 1; }
[[ "$AGENT_NAME" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ && "$AGENT_NAME" != *"example.invalid"* && "$AGENT_NAME" != "$SERVER_NAME" ]] || { echo "Configure distinct agent DNS name first." >&2; exit 1; }

TMP=$(mktemp -d "$STATE/.pki-stage.XXXXXX")
chmod 0700 "$TMP"
trap 'rm -rf -- "$TMP"' EXIT
install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0644 "$ROOT_PEM" "$TMP/root.pem"
install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0644 "$ISSUER_PEM" "$TMP/issuer.pem"
install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0644 "$SERVER_PEM" "$TMP/server.pem"

openssl verify -CAfile "$TMP/root.pem" "$TMP/root.pem"
openssl x509 -in "$TMP/root.pem" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$TMP/root.pem" -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:1'
openssl x509 -in "$TMP/root.pem" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$TMP/root.pem" -noout -ext keyUsage | grep -q 'Certificate Sign'
openssl x509 -in "$TMP/root.pem" -checkend 2592000 -noout
openssl verify -CAfile "$TMP/root.pem" "$TMP/issuer.pem"
openssl x509 -in "$TMP/issuer.pem" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$TMP/issuer.pem" -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:0'
openssl x509 -in "$TMP/issuer.pem" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$TMP/issuer.pem" -noout -ext keyUsage | grep -q 'Certificate Sign'
openssl x509 -in "$TMP/issuer.pem" -checkend 604800 -noout
openssl verify -purpose sslserver -CAfile "$TMP/root.pem" -verify_hostname "$SERVER_NAME" "$TMP/server.pem"
openssl verify -purpose sslserver -CAfile "$TMP/root.pem" -verify_hostname "$AGENT_NAME" "$TMP/server.pem"
openssl x509 -in "$TMP/server.pem" -noout -ext subjectAltName | grep -Fq "DNS:$SERVER_NAME"
openssl x509 -in "$TMP/server.pem" -noout -ext subjectAltName | grep -Fq "DNS:$AGENT_NAME"
openssl x509 -in "$TMP/server.pem" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$TMP/server.pem" -noout -ext basicConstraints | grep -q 'CA:FALSE'
openssl x509 -in "$TMP/server.pem" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$TMP/server.pem" -noout -ext keyUsage | grep -q 'Digital Signature'
openssl x509 -in "$TMP/server.pem" -noout -ext extendedKeyUsage | grep -q 'TLS Web Server Authentication'
openssl x509 -in "$TMP/server.pem" -checkend 604800 -noout

openssl x509 -in "$TMP/root.pem" -outform DER -out "$TMP/root.der"
openssl x509 -in "$TMP/issuer.pem" -outform DER -out "$TMP/issuer.der"
openssl x509 -in "$TMP/server.pem" -outform DER -out "$TMP/server.der"
SERVER_KEY_REL="tls/server.pkcs8"
if [[ "$ROTATE_SERVER" == 1 ]]; then
    SERVER_KEY_REL="tls/server-next.pkcs8"
fi
for pair in "issuer/issuer.pkcs8:issuer.pem" "$SERVER_KEY_REL:server.pem"; do
    key="${pair%%:*}"
    cert="${pair#*:}"
    [[ -f "$STATE/$key" && ! -L "$STATE/$key" && -s "$STATE/$key" && "$(stat -c '%U:%G' "$STATE/$key")" == "$SERVICE_USER:$SERVICE_USER" && "$(stat -c '%a' "$STATE/$key")" == "600" ]] || {
        echo "Missing or unsafe generated private key: $STATE/$key" >&2; exit 1;
    }
    cert_pub=$(openssl x509 -in "$TMP/$cert" -pubkey -noout | openssl pkey -pubin -outform DER | sha256sum | awk '{print $1}')
    key_pub=$(openssl pkey -inform DER -in "$STATE/$key" -pubout -outform DER | sha256sum | awk '{print $1}')
    [[ "$cert_pub" == "$key_pub" ]] || { echo "Certificate/private-key mismatch: $cert" >&2; exit 1; }
done

# Stage privately as root, then atomically replace destination entries (never follow .new symlinks).
install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0644 "$TMP/root.der" "$TMP/root.install"
install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0644 "$TMP/issuer.der" "$TMP/issuer.install"
install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0644 "$TMP/server.der" "$TMP/server.install"
if [[ "$ROTATE_SERVER" == 1 ]]; then
    install -o "$SERVICE_USER" -g "$SERVICE_USER" -m 0600 "$STATE/tls/server-next.pkcs8" "$TMP/server-key.install"
fi
mv -fT "$TMP/root.install" "$STATE/issuer/root.der"
mv -fT "$TMP/issuer.install" "$STATE/issuer/issuer.der"
mv -fT "$TMP/server.install" "$STATE/tls/server.der"
if [[ "$ROTATE_SERVER" == 1 ]]; then
    mv -fT "$TMP/server-key.install" "$STATE/tls/server.pkcs8"
    rm -f -- "$STATE/tls/server-next.key" "$STATE/tls/server-next.csr" "$STATE/tls/server-next.pkcs8"
    rm -f -- "$STATE/tls/server.key" "$STATE/tls/server.csr"
    echo "Validated and installed new server certificate and key. Stop/start the service to activate it."
else
    echo "Validated and installed public PKI certificates. Private keys were not replaced."
fi
