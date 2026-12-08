#!/usr/bin/env bash
# Offline, explicit operator-approved CSR issuance pilot. No production service or automatic trust.
# Usage: issue-profile-certificate.sh CA_PEM CA_KEY CSR_DER APPROVED_CSR_SHA256 > leaf.der
set -euo pipefail
umask 077
if [[ $# != 4 ]]; then
    echo 'Usage: issue-profile-certificate.sh CA_PEM CA_KEY CSR_DER APPROVED_CSR_SHA256' >&2
    exit 2
fi
ca=$1
key=$2
csr=$3
expected=$4
[[ "$expected" =~ ^[0-9a-f]{64}$ ]] || { echo 'Expected approved CSR SHA-256' >&2; exit 2; }
for f in "$ca" "$key" "$csr"; do
    [[ -f "$f" && ! -L "$f" ]] || { echo 'Regular input files required' >&2; exit 2; }
done
[[ "$(stat -c '%u' -- "$key")" == "$(id -u)" && "$(stat -c '%a' -- "$key")" == 600 ]] ||
    { echo 'CA key must be owner-only mode 0600' >&2; exit 2; }
size=$(stat -c '%s' -- "$csr")
(( size > 0 && size <= 32768 )) || { echo 'Invalid CSR size' >&2; exit 2; }
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
# Verify the exact snapshot, not a path subsequently supplied to the signer.
cp -- "$csr" "$temp/request.der"
size=$(stat -c '%s' -- "$temp/request.der")
(( size > 0 && size <= 32768 )) || exit 2
actual=$(sha256sum "$temp/request.der" | cut -d ' ' -f 1)
[[ "$actual" == "$expected" ]] || { echo 'CSR does not match approved SHA-256' >&2; exit 1; }
openssl req -inform DER -in "$temp/request.der" -verify -noout >&2
cat > "$temp/leaf.cnf" <<'EXT'
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=clientAuth
EXT
# Never copy requested extensions. The CSR subject is display metadata, not device authority.
openssl x509 -req -inform DER -in "$temp/request.der" -CA "$ca" -CAkey "$key" \
    -set_serial "0x$(openssl rand -hex 16)" -sha256 -days 7 -copy_extensions none \
    -extfile "$temp/leaf.cnf" -out "$temp/leaf.pem" >&2
openssl verify -purpose sslclient -CAfile "$ca" "$temp/leaf.pem" >&2
openssl x509 -in "$temp/leaf.pem" -outform DER
