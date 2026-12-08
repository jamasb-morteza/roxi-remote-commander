#!/usr/bin/env bash
# Run ONLY on the offline Root CA machine. The Root key never leaves that machine.
set -Eeuo pipefail
umask 077

if [[ $# -ne 7 ]]; then
    echo "Usage: $0 ROOT_CERT_PEM ROOT_KEY CSR_PEM intermediate|server DNS_ISSUER DNS_AGENT APPROVED_CSR_SHA256" >&2
    exit 2
fi
ROOT_CERT=$1
ROOT_KEY=$2
CSR=$3
KIND=$4
ISSUER_DNS=$5
AGENT_DNS=$6
EXPECTED=$7

[[ "$KIND" == intermediate || "$KIND" == server ]] || { echo "Invalid certificate kind." >&2; exit 2; }
[[ "$EXPECTED" =~ ^[0-9a-f]{64}$ ]] || { echo "Approved CSR SHA-256 required." >&2; exit 2; }
for name in "$ISSUER_DNS" "$AGENT_DNS"; do
    [[ "$name" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$ ]] || { echo "Invalid DNS SAN." >&2; exit 2; }
done
[[ "$ISSUER_DNS" != "$AGENT_DNS" ]] || { echo "Issuer and agent DNS names must differ." >&2; exit 2; }
for f in "$ROOT_CERT" "$ROOT_KEY" "$CSR"; do
    [[ -f "$f" && ! -L "$f" ]] || { echo "Regular non-symlink input files required." >&2; exit 2; }
done
[[ "$(stat -c '%u' "$ROOT_KEY")" == "$(id -u)" && "$(stat -c '%a' "$ROOT_KEY")" == 600 ]] || {
    echo "Offline Root key must be owned by current user and mode 0600." >&2; exit 2;
}
[[ "$(stat -c '%s' "$CSR")" -le 32768 ]] || { echo "CSR too large." >&2; exit 2; }

TMP=$(mktemp -d)
trap 'rm -rf -- "$TMP"' EXIT
cp -- "$CSR" "$TMP/request.pem"
[[ "$(sha256sum "$TMP/request.pem" | cut -d ' ' -f1)" == "$EXPECTED" ]] || {
    echo "CSR digest does not match independently approved digest." >&2; exit 1;
}
openssl x509 -in "$ROOT_CERT" -noout -checkend 2592000
openssl verify -CAfile "$ROOT_CERT" "$ROOT_CERT"
openssl x509 -in "$ROOT_CERT" -noout -ext basicConstraints | grep -q 'X509v3 Basic Constraints: critical'
openssl x509 -in "$ROOT_CERT" -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:1'
openssl x509 -in "$ROOT_CERT" -noout -ext keyUsage | grep -q 'X509v3 Key Usage: critical'
openssl x509 -in "$ROOT_CERT" -noout -ext keyUsage | grep -q 'Certificate Sign'
openssl pkey -in "$ROOT_KEY" -pubout -outform DER > "$TMP/root-key.pub"
openssl x509 -in "$ROOT_CERT" -pubkey -noout | openssl pkey -pubin -outform DER > "$TMP/root-cert.pub"
cmp -s "$TMP/root-key.pub" "$TMP/root-cert.pub" || { echo "Root certificate/key mismatch." >&2; exit 1; }
openssl req -in "$TMP/request.pem" -verify -noout

if [[ "$KIND" == intermediate ]]; then
    DAYS=730
    cat > "$TMP/extensions.cnf" <<'EXT'
basicConstraints=critical,CA:TRUE,pathlen:0
keyUsage=critical,keyCertSign,cRLSign
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid,issuer
EXT
else
    DAYS=90
    cat > "$TMP/extensions.cnf" <<EXT
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
subjectAltName=DNS:$ISSUER_DNS,DNS:$AGENT_DNS
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid,issuer
EXT
fi

openssl x509 -req -sha256 -in "$TMP/request.pem" -CA "$ROOT_CERT" -CAkey "$ROOT_KEY" \
    -set_serial "0x$(openssl rand -hex 16)" -days "$DAYS" -extfile "$TMP/extensions.cnf" \
    -out "$TMP/signed.pem"
openssl verify -CAfile "$ROOT_CERT" "$TMP/signed.pem"
if [[ "$KIND" == intermediate ]]; then
    openssl x509 -in "$TMP/signed.pem" -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:0'
else
    openssl verify -purpose sslserver -CAfile "$ROOT_CERT" -verify_hostname "$ISSUER_DNS" "$TMP/signed.pem"
    openssl verify -purpose sslserver -CAfile "$ROOT_CERT" -verify_hostname "$AGENT_DNS" "$TMP/signed.pem"
fi
cat "$TMP/signed.pem"
