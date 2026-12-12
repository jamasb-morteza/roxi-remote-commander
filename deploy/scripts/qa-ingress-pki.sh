#!/usr/bin/env bash
# Private ephemeral fixture only. Distinct from the Agent managed PKI.
set -Eeuo pipefail
umask 077
root="${ROXI_QA_INTEGRATED_ROOT:?}"
pki="${1:?}"
[[ "${ROXI_QA_INGRESS:-}" == 1 && "$root" =~ ^/tmp/roxi-runtime-staging\.[a-zA-Z0-9]+/services$ ]]
[[ -d "$root" && ! -L "$root" && "$(stat -c '%u:%a' "${root%/services}")" == "$(id -u):700" ]]
dir="$root/ingress"
mkdir "$dir"
cd "$dir"
ca() {
    openssl ecparam -name prime256v1 -genkey -noout -out "$1.key"
    openssl req -new -x509 -key "$1.key" -days 1 -sha256 -subj "/CN=Roxi disposable $1" \
      -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' \
      -addext 'keyUsage=critical,keyCertSign,cRLSign' -out "$1.pem"
}
leaf() {
    local name=$1 issuer=$2 usage=$3
    openssl ecparam -name prime256v1 -genkey -noout -out "$name.key"
    openssl req -new -key "$name.key" -subj "/CN=$name.qa.invalid" -out "$name.csr"
    openssl x509 -req -in "$name.csr" -CA "$issuer.pem" -CAkey "$issuer.key" -CAcreateserial \
      -days 1 -sha256 -extfile <(printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=%s\nsubjectAltName=DNS:%s.qa.invalid\n' "$usage" "$name") -out "$name.pem"
    openssl verify -purpose "ssl${usage%Auth}" -CAfile "$issuer.pem" "$name.pem" >/dev/null
}
# openssl purpose names are sslserver and sslclient.
ca backend-ca
ca ingress-client-ca
leaf roxi-web backend-ca serverAuth
leaf roxi-mcp backend-ca serverAuth
leaf roxi-ingress ingress-client-ca clientAuth
for role in web mcp; do
    target="$root/roxi_qa_$role"
    openssl x509 -in "roxi-$role.pem" -outform DER -out "$target/cert.der"
    openssl pkcs8 -topk8 -nocrypt -in "roxi-$role.key" -outform DER -out "$target/key.der"
    openssl x509 -in ingress-client-ca.pem -outform DER -out "$target/ingress-ca.der"
done
cp "$pki/server.pem" public.pem
cp "$pki/server.key" public.key
# Only leaf/client keys are retained in this disposable directory.
rm -f backend-ca.key ingress-client-ca.key roxi-web.key roxi-mcp.key ./*.csr ./*.srl

if [[ "${ROXI_QA_JOB_IPC:-0}" == 1 ]]; then
    ca authority-ca
    leaf roxi-job-authority authority-ca serverAuth
    leaf roxi-gateway-ipc authority-ca clientAuth
    for role in roxi_qa_gateway roxi_operational_transport; do
        if [[ "$role" == roxi_qa_gateway ]]; then own=roxi-gateway-ipc; peer=roxi-job-authority; else own=roxi-job-authority; peer=roxi-gateway-ipc; fi
        target="$root/$role"
        openssl x509 -in authority-ca.pem -outform DER -out "$target/ipc-ca.der"
        openssl x509 -in "$own.pem" -outform DER -out "$target/ipc-cert.der"
        openssl pkcs8 -topk8 -nocrypt -in "$own.key" -outform DER -out "$target/ipc-key.der"
        openssl x509 -in "$peer.pem" -outform DER -out "$target/ipc-peer.der"
    done
    rm -f authority-ca.key roxi-job-authority.key roxi-gateway-ipc.key ./*.csr ./*.srl
fi
