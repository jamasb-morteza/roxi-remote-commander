#!/usr/bin/env bash
set -euo pipefail
umask 077

TARGET_DIR="${1:-storage/local/mtls}"
FORCE="${2:-}"

if [[ -e "${TARGET_DIR}/ca.pem" && "${FORCE}" != "--force" ]]; then
  echo "mTLS PKI already exists in ${TARGET_DIR}; verifying existing certificates..."
  openssl verify -CAfile "${TARGET_DIR}/ca.pem" "${TARGET_DIR}/server.pem" "${TARGET_DIR}/agent.pem"
  exit 0
fi

mkdir -p "${TARGET_DIR}"
chmod 0700 "${TARGET_DIR}"

# 1. Local ECDSA P-256 Certificate Authority
openssl ecparam -name prime256v1 -genkey -noout -out "${TARGET_DIR}/ca.key"
chmod 0600 "${TARGET_DIR}/ca.key"
openssl req -x509 -new -key "${TARGET_DIR}/ca.key" -sha256 -days 365 \
  -subj "/CN=Roxi Local mTLS CA" \
  -addext "basicConstraints=critical,CA:TRUE,pathlen:1" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -out "${TARGET_DIR}/ca.pem"

# 2. Server TLS certificate (serverAuth + localhost/127.0.0.1 SAN)
openssl ecparam -name prime256v1 -genkey -noout -out "${TARGET_DIR}/server.key"
chmod 0600 "${TARGET_DIR}/server.key"
openssl req -new -key "${TARGET_DIR}/server.key" \
  -subj "/CN=localhost" \
  -out "${TARGET_DIR}/server.csr"
openssl x509 -req -in "${TARGET_DIR}/server.csr" \
  -CA "${TARGET_DIR}/ca.pem" -CAkey "${TARGET_DIR}/ca.key" -CAcreateserial \
  -sha256 -days 365 \
  -extfile <(printf "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n") \
  -out "${TARGET_DIR}/server.pem"

# 3. Agent mTLS client certificate (clientAuth)
openssl ecparam -name prime256v1 -genkey -noout -out "${TARGET_DIR}/agent.key"
chmod 0600 "${TARGET_DIR}/agent.key"
openssl req -new -key "${TARGET_DIR}/agent.key" \
  -subj "/CN=roxi-agent" \
  -out "${TARGET_DIR}/agent.csr"
openssl x509 -req -in "${TARGET_DIR}/agent.csr" \
  -CA "${TARGET_DIR}/ca.pem" -CAkey "${TARGET_DIR}/ca.key" -CAcreateserial \
  -sha256 -days 365 \
  -extfile <(printf "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth\n") \
  -out "${TARGET_DIR}/agent.pem"

rm -f "${TARGET_DIR}/server.csr" "${TARGET_DIR}/agent.csr" "${TARGET_DIR}/ca.srl"
chmod 0644 "${TARGET_DIR}/ca.pem" "${TARGET_DIR}/server.pem" "${TARGET_DIR}/agent.pem"

openssl verify -CAfile "${TARGET_DIR}/ca.pem" "${TARGET_DIR}/server.pem" "${TARGET_DIR}/agent.pem"
echo "Issued mTLS PKI in ${TARGET_DIR}"
