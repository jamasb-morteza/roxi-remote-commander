#!/usr/bin/env bash
set -Eeuo pipefail

APP_ROOT="/opt/roxi-remote-commander"
UNIT_SOURCE="$APP_ROOT/deploy/systemd/roxi-managed-transport.service.example"
ENV_SOURCE="$APP_ROOT/deploy/systemd/managed-transport.env.example"
UNIT_DEST="/etc/systemd/system/roxi-managed-transport.service"
BINARY_DEST="/usr/local/lib/roxi-transport/roxi-remote-commander"
BINARY_SOURCE="${ROXI_RELEASE_BINARY:-$APP_ROOT/target/release/roxi-remote-commander}"
ENV_DEST="/etc/roxi/managed-transport.env"
STATE_ROOT="/var/lib/roxi-transport"
MODE="--prepare"
if [[ "$#" -gt 0 ]]; then MODE="$1"; fi

[[ "$EUID" -eq 0 ]] || { echo "Run as root." >&2; exit 1; }
[[ "$MODE" == "--prepare" || "$MODE" == "--activate" ]] || { echo "Usage: $0 [--prepare|--activate]" >&2; exit 2; }
[[ -f "$UNIT_SOURCE" && -f "$ENV_SOURCE" ]] || { echo "Missing deployment artifacts." >&2; exit 1; }

if ! id roxi-transport >/dev/null 2>&1; then
    useradd --system --user-group --home-dir "$STATE_ROOT" --no-create-home --shell /usr/sbin/nologin roxi-transport
fi
PASSWD_ENTRY=$(getent passwd roxi-transport)
[[ -n "$PASSWD_ENTRY" && "$(printf '%s' "$PASSWD_ENTRY" | cut -d: -f6)" == "$STATE_ROOT" && "$(printf '%s' "$PASSWD_ENTRY" | cut -d: -f7)" == "/usr/sbin/nologin" && "$(id -gn roxi-transport)" == "roxi-transport" ]] || {
    echo "Existing roxi-transport account does not match the required system identity." >&2; exit 1;
}
[[ ! -L "$STATE_ROOT" && ! -L "$STATE_ROOT/issuer" && ! -L "$STATE_ROOT/tls" ]] || {
    echo "Transport state paths must not be symlinks." >&2; exit 1;
}
install -d -o roxi-transport -g roxi-transport -m 0700 "$STATE_ROOT" "$STATE_ROOT/issuer" "$STATE_ROOT/tls"
install -d -o root -g roxi-transport -m 0750 /etc/roxi
install -d -o root -g root -m 0755 /usr/local/lib/roxi-transport
if [[ ! -e "$ENV_DEST" ]]; then
    install -o root -g roxi-transport -m 0640 "$ENV_SOURCE" "$ENV_DEST"
    echo "Created environment template. Replace APP_KEY and DATABASE_URL securely."
fi
install -o root -g root -m 0644 "$UNIT_SOURCE" "$UNIT_DEST"
systemctl daemon-reload

if [[ "$MODE" == "--prepare" ]]; then
    echo "Dedicated account, private directories and unit prepared; service remains disabled."
    echo "Next: generate issuer/server CSRs, sign them on the offline Root CA, and install only public certs plus online private keys."
    exit 0
fi

[[ -n "$BINARY_SOURCE" && -x "$BINARY_SOURCE" ]] || { echo "Set ROXI_RELEASE_BINARY to the exact executable release artifact (Cargo uses a configured build-dir)." >&2; exit 1; }
grep -qx 'APP_ENV=production' "$ENV_DEST" || { echo "APP_ENV must be production." >&2; exit 1; }
grep -qx 'APP_DEBUG=false' "$ENV_DEST" || { echo "APP_DEBUG must be false." >&2; exit 1; }
grep -qx 'ROXI_MANAGED_TRANSPORT_ENABLED=1' "$ENV_DEST" || { echo "Production switch must be explicitly enabled after review." >&2; exit 1; }
APP_KEY_VALUE=$(sed -n 's/^APP_KEY=//p' "$ENV_DEST" | head -1)
[[ "$APP_KEY_VALUE" =~ ^base64:[A-Za-z0-9+/=]+$ ]] || { echo "A real base64 APP_KEY must be configured." >&2; exit 1; }
APP_KEY_BYTES=$(printf '%s' "${APP_KEY_VALUE#base64:}" | base64 -d 2>/dev/null | wc -c)
[[ "$APP_KEY_BYTES" -eq 32 ]] || { echo "APP_KEY must decode to exactly 32 bytes." >&2; exit 1; }
grep -q '^DATABASE_URL=postgres://roxi_transport:' "$ENV_DEST" || { echo "Use the restricted roxi_transport database role." >&2; exit 1; }
! grep -q 'URL_ENCODED_PASSWORD\|REPLACE_WITH' "$ENV_DEST" || { echo "Environment file still contains placeholders." >&2; exit 1; }
grep -qx 'DB_CONNECTION=postgres' "$ENV_DEST" || { echo "Managed transport requires PostgreSQL." >&2; exit 1; }
! grep -Eq '^(DB_WRITE_URL|DB_READ_HOSTS|LARAVEL_CLOUD)=' "$ENV_DEST" || { echo "Database routing overrides are forbidden for the isolated transport role." >&2; exit 1; }
grep -qx 'ROXI_MANAGED_CA_DIRECTORY=/var/lib/roxi-transport/issuer' "$ENV_DEST" || { echo "Unexpected issuer key directory." >&2; exit 1; }
grep -qx 'ROXI_MANAGED_TLS_DIRECTORY=/var/lib/roxi-transport/tls' "$ENV_DEST" || { echo "Unexpected TLS key directory." >&2; exit 1; }
grep -qx 'ROXI_MANAGED_HTTPS_BIND=127.0.0.1:18741' "$ENV_DEST" || { echo "HTTPS listener must remain on its reviewed loopback address." >&2; exit 1; }
grep -qx 'ROXI_MANAGED_WSS_BIND=127.0.0.1:18742' "$ENV_DEST" || { echo "WSS listener must remain on its reviewed loopback address." >&2; exit 1; }
SERVER_NAME="$(sed -n 's/^ROXI_MANAGED_TLS_SERVER_NAME=//p' "$ENV_DEST" | head -1)"
AGENT_NAME="$(sed -n 's/^ROXI_MANAGED_AGENT_SERVER_NAME=//p' "$ENV_DEST" | head -1)"
[[ "$SERVER_NAME" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ && "$SERVER_NAME" != *"example.invalid"* ]] || { echo "Set a valid production issuer TLS DNS name." >&2; exit 1; }
[[ "$AGENT_NAME" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ && "$AGENT_NAME" != *"example.invalid"* && "$AGENT_NAME" != "$SERVER_NAME" ]] || { echo "Set a distinct production agent TLS DNS name." >&2; exit 1; }
for path in "$STATE_ROOT/issuer/root.der" "$STATE_ROOT/issuer/issuer.der" "$STATE_ROOT/issuer/issuer.pkcs8" "$STATE_ROOT/tls/server.der" "$STATE_ROOT/tls/server.pkcs8"; do
    [[ -f "$path" && ! -L "$path" && -s "$path" ]] || { echo "Missing/unsafe PKI file: $path" >&2; exit 1; }
    [[ "$(stat -c '%u' "$path")" == "$(id -u roxi-transport)" ]] || { echo "Wrong PKI owner: $path" >&2; exit 1; }
done
for path in "$STATE_ROOT/issuer" "$STATE_ROOT/tls"; do
    [[ -d "$path" && ! -L "$path" && "$(stat -c '%a' "$path")" == "700" && "$(stat -c '%U:%G' "$path")" == "roxi-transport:roxi-transport" ]] || {
        echo "Directory must be a real roxi-transport-owned 0700 directory: $path" >&2; exit 1;
    }
done
[[ ! -e "$STATE_ROOT/issuer/root.key" ]] || { echo "Offline Root private key must never be installed here." >&2; exit 1; }
for path in "$STATE_ROOT/issuer/issuer.pkcs8" "$STATE_ROOT/tls/server.pkcs8"; do
    [[ "$(stat -c '%a' "$path")" == "600" ]] || { echo "Private key must be 0600: $path" >&2; exit 1; }
done
[[ -f "$ENV_DEST" && ! -L "$ENV_DEST" && "$(stat -c '%a' "$ENV_DEST")" == "640" && "$(stat -c '%U:%G' "$ENV_DEST")" == "root:roxi-transport" ]] || {
    echo "Environment file must be root:roxi-transport mode 0640." >&2; exit 1;
}

TMP_PKI="$(mktemp -d)"
trap 'rm -rf "$TMP_PKI"' EXIT
openssl x509 -inform DER -in "$STATE_ROOT/issuer/root.der" -out "$TMP_PKI/root.pem"
openssl x509 -inform DER -in "$STATE_ROOT/issuer/issuer.der" -out "$TMP_PKI/issuer.pem"
openssl x509 -inform DER -in "$STATE_ROOT/tls/server.der" -out "$TMP_PKI/server.pem"
# Verify the offline trust anchor itself, then the path-length-zero online issuer.
openssl verify -CAfile "$TMP_PKI/root.pem" "$TMP_PKI/root.pem"
openssl x509 -in "$TMP_PKI/root.pem" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$TMP_PKI/root.pem" -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:1'
openssl x509 -in "$TMP_PKI/root.pem" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$TMP_PKI/root.pem" -noout -ext keyUsage | grep -q 'Certificate Sign'
openssl x509 -in "$TMP_PKI/root.pem" -checkend 2592000 -noout
openssl verify -CAfile "$TMP_PKI/root.pem" "$TMP_PKI/issuer.pem"
openssl x509 -in "$TMP_PKI/issuer.pem" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$TMP_PKI/issuer.pem" -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:0'
openssl x509 -in "$TMP_PKI/issuer.pem" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$TMP_PKI/issuer.pem" -noout -ext keyUsage | grep -q 'Certificate Sign'
openssl x509 -in "$TMP_PKI/issuer.pem" -checkend 604800 -noout
# The same server leaf is used by both dedicated listeners; both DNS SANs are mandatory.
openssl verify -purpose sslserver -CAfile "$TMP_PKI/root.pem" -verify_hostname "$SERVER_NAME" "$TMP_PKI/server.pem"
openssl verify -purpose sslserver -CAfile "$TMP_PKI/root.pem" -verify_hostname "$AGENT_NAME" "$TMP_PKI/server.pem"
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext subjectAltName | grep -Fq "DNS:$SERVER_NAME"
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext subjectAltName | grep -Fq "DNS:$AGENT_NAME"
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext basicConstraints | grep -q 'CA:FALSE'
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext keyUsage | grep -q 'Digital Signature'
openssl x509 -in "$TMP_PKI/server.pem" -noout -ext extendedKeyUsage | grep -q "TLS Web Server Authentication"
openssl x509 -in "$TMP_PKI/server.pem" -checkend 604800 -noout
ISSUER_CERT_KEY="$(openssl x509 -in "$TMP_PKI/issuer.pem" -pubkey -noout | openssl pkey -pubin -outform DER | sha256sum | awk '{print $1}')"
ISSUER_PRIVATE_KEY="$(openssl pkey -inform DER -in "$STATE_ROOT/issuer/issuer.pkcs8" -pubout -outform DER | sha256sum | awk '{print $1}')"
SERVER_CERT_KEY="$(openssl x509 -in "$TMP_PKI/server.pem" -pubkey -noout | openssl pkey -pubin -outform DER | sha256sum | awk '{print $1}')"
SERVER_PRIVATE_KEY="$(openssl pkey -inform DER -in "$STATE_ROOT/tls/server.pkcs8" -pubout -outform DER | sha256sum | awk '{print $1}')"
[[ "$ISSUER_CERT_KEY" == "$ISSUER_PRIVATE_KEY" && "$SERVER_CERT_KEY" == "$SERVER_PRIVATE_KEY" ]] || {
    echo "Certificate/private-key mismatch." >&2; exit 1;
}
# Replace the executable only after every configuration and PKI check passed.
install -o root -g root -m 0755 "$BINARY_SOURCE" "$BINARY_DEST"
if systemctl is-active --quiet roxi-managed-transport.service; then
    systemctl restart roxi-managed-transport.service
else
    systemctl enable --now roxi-managed-transport.service
fi
systemctl --no-pager --full status roxi-managed-transport.service
for attempt in {1..10}; do
    if ss -ltnH | awk '{print $4}' | grep -qx '127.0.0.1:18741'         && ss -ltnH | awk '{print $4}' | grep -qx '127.0.0.1:18742'; then
        echo "Both managed transport listeners are bound to loopback."
        exit 0
    fi
    sleep 1
done
echo "Managed transport did not open both expected loopback listeners." >&2
systemctl --no-pager --full status roxi-managed-transport.service >&2 || true
exit 1
