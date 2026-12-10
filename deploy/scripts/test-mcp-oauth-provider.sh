#!/usr/bin/env bash
# Explicit isolated real IdP acceptance. No system Java, container or existing realm.
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
[[ "$(id -u)" != 0 ]] || { echo 'Run as an unprivileged developer'; exit 2; }
[[ "$(uname -m)" == x86_64 ]] || { echo 'This fixture is pinned to Linux x86_64'; exit 2; }
[[ "$(df -Pk /tmp | awk 'END {print $4}')" -ge 2097152 ]] || { echo 'Need 2 GiB temporary disk headroom'; exit 2; }
umask 077
tmp="$(mktemp -d /tmp/roxi-oauth-idp-qa.XXXXXXXX)"
server_pid=''
cleanup(){
    if [[ -n "$server_pid" ]]; then
        kill -TERM -- "-$server_pid" 2>/dev/null || true
        for _ in {1..20}; do kill -0 "$server_pid" 2>/dev/null || break; sleep .25; done
        kill -KILL -- "-$server_pid" 2>/dev/null || true
        wait "$server_pid" 2>/dev/null || true
    fi
    rm -rf -- "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
# Official release assets, pinned SHA-256 from the release metadata.
fetch(){
    curl --proto '=https' --proto-redir '=https' -fLsS --connect-timeout 10 --max-time 150 "$1" -o "$2"
    printf '%s  %s\n' "$3" "$2" | sha256sum -c -
}
echo 'Downloading pinned Keycloak 26.8.2 and Temurin Java 21 into private temporary directory'
fetch https://github.com/keycloak/keycloak/releases/download/26.8.2/keycloak-26.8.2.tar.gz "$tmp/keycloak.tar.gz" dd124787283918bc597628887168333465ee2a811a389e0003569e52be7e487f &
a=$!
fetch 'https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jre_x64_linux_hotspot_21.0.13.1_2.tar.gz' "$tmp/java.tar.gz" 18f44fab9065217f3ba61d0eef8a7b5f3c3713aa7293001b0d4ac10ede3850f0 &
b=$!
wait "$a"; wait "$b"
mkdir "$tmp/kc" "$tmp/java"
tar --no-same-owner -xzf "$tmp/keycloak.tar.gz" -C "$tmp/kc" --strip-components=1
tar --no-same-owner -xzf "$tmp/java.tar.gz" -C "$tmp/java" --strip-components=1
rm -- "$tmp/keycloak.tar.gz" "$tmp/java.tar.gz"
port="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')"
export ROXI_QA_ISSUER="https://127.0.0.1:$port/realms/roxi-qa"
export ROXI_QA_RESOURCE='https://roxi.example.invalid/api/mcp/projects'
if [[ -n "${ROXI_QA_MCP_SDK_DIR:-}" ]]; then
    [[ -d "$ROXI_QA_MCP_SDK_DIR/dist/esm/client" ]] || { echo 'Set ROXI_QA_MCP_SDK_DIR to the installed MCP SDK package directory'; exit 2; }
    sdk_version="$(node -p 'require(process.env.ROXI_QA_MCP_SDK_DIR+"/package.json").version')"
    [[ "$sdk_version" == 1.32.2 ]] || { echo 'Use @modelcontextprotocol/sdk 1.32.2 for this acceptance'; exit 2; }
    mcp_port="$(python3 -c 'import socket,sys; s=socket.socket(); s.bind(("127.0.0.1",0)); p=s.getsockname()[1]; assert p!=int(sys.argv[1]); print(p)' "$port")"
    export ROXI_QA_RESOURCE="https://127.0.0.1:$mcp_port/api/mcp/projects"
fi
export ROXI_QA_IDP_DIR="$tmp"
export ROXI_QA_CA="$tmp/ca.pem"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=Roxi OAuth disposable CA' -addext 'basicConstraints=critical,CA:TRUE' -keyout "$tmp/ca.key" -out "$tmp/ca.pem" >/dev/null 2>&1
openssl req -new -newkey rsa:2048 -nodes -subj '/CN=127.0.0.1' -keyout "$tmp/server.key" -out "$tmp/server.csr" >/dev/null 2>&1
printf 'basicConstraints=critical,CA:FALSE\nsubjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n' >"$tmp/ext.cnf"
openssl x509 -req -in "$tmp/server.csr" -CA "$tmp/ca.pem" -CAkey "$tmp/ca.key" -CAcreateserial -days 1 -extfile "$tmp/ext.cnf" -out "$tmp/server.pem" >/dev/null 2>&1
if [[ -n "${ROXI_QA_MCP_SDK_DIR:-}" ]]; then
    openssl x509 -in "$tmp/server.pem" -outform DER -out "$tmp/mcp-cert.der"
    openssl pkcs8 -topk8 -nocrypt -in "$tmp/server.key" -outform DER -out "$tmp/mcp-key.der"
fi
mkdir -p "$tmp/kc/data/import"
python3 tests/fixtures/mcp_oauth_keycloak.py prepare
echo 'Starting disposable Keycloak on a private loopback HTTPS port'
setsid env JAVA_HOME="$tmp/java" PATH="$tmp/java/bin:$PATH" JAVA_OPTS_APPEND="-Xms128m -Xmx512m -XX:ActiveProcessorCount=2" \
    "$tmp/kc/bin/kc.sh" start-dev --import-realm --http-host=127.0.0.1 --http-enabled=false --https-port="$port" \
    --hostname="https://127.0.0.1:$port" --https-certificate-file="$tmp/server.pem" --https-certificate-key-file="$tmp/server.key" \
    >"$tmp/keycloak.log" 2>&1 &
server_pid=$!
ready=0
for _ in {1..90}; do
    if curl --noproxy '*' --cacert "$ROXI_QA_CA" -fsS --max-time 2 "$ROXI_QA_ISSUER/.well-known/openid-configuration" >"$tmp/discovery.json" 2>/dev/null; then ready=1;break;fi
    if ! kill -0 "$server_pid" 2>/dev/null; then break;fi
    sleep 1
done
if [[ "$ready" != 1 ]]; then
    echo 'Disposable IdP did not become ready; last startup lines:'
    tail -12 "$tmp/keycloak.log"
    exit 1
fi
python3 tests/fixtures/mcp_oauth_keycloak.py exchange
export PATH="$HOME/.cargo/bin:$PATH"
bash scripts/test.sh --test mcp_oauth_provider real_provider_pkce_token_acceptance -- --ignored --nocapture
python3 tests/fixtures/mcp_oauth_keycloak.py revoke
bash scripts/test.sh --test mcp_oauth_provider -- --ignored --nocapture revoked_provider_token_is_denied
echo 'PASS: real provider PKCE, token introspection, MCP identity mapping and provider revocation'
