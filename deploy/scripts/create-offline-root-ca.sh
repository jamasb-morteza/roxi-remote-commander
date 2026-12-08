#!/usr/bin/env bash
# Run on a dedicated offline CA machine. The generated Root key is encrypted at rest.
set -Eeuo pipefail
umask 077

OUT="${1:-./roxi-root-ca}"
[[ ! -e "$OUT" ]] || { echo "Refusing to overwrite existing CA directory: $OUT" >&2; exit 1; }
mkdir -m 0700 -- "$OUT"
OUT=$(cd "$OUT" && pwd -P)
cd "$OUT"

echo "Generating encrypted P-384 offline Root key. OpenSSL will prompt for a strong passphrase."
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -aes-256-cbc -out root.key
chmod 0600 root.key

openssl req -x509 -new -sha384 -key root.key -days 3650 \
    -subj '/CN=Roxi Offline Root CA' \
    -addext 'basicConstraints=critical,CA:TRUE,pathlen:1' \
    -addext 'keyUsage=critical,keyCertSign,cRLSign' \
    -addext 'subjectKeyIdentifier=hash' \
    -out root.pem
openssl x509 -in root.pem -outform DER -out root.der
chmod 0644 root.pem root.der

openssl verify -CAfile root.pem root.pem
openssl x509 -in root.pem -noout -ext basicConstraints | grep -Eq 'CA:TRUE, pathlen:1'
openssl x509 -in root.pem -noout -ext keyUsage | grep -q 'Certificate Sign'
openssl x509 -in root.pem -checkend 31536000 -noout

echo "Offline Root CA created at: $OUT"
echo "SHA-256 fingerprint:"
openssl x509 -in root.pem -noout -fingerprint -sha256
echo "Keep root.key offline and encrypted. Transfer root.pem/root.der only when provisioning the transport host."
