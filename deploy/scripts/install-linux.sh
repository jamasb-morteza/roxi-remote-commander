#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "${ROOT_DIR}"

PROFILE_FLAG="--release"
if [[ "${1:-}" == "--debug" ]]; then
  PROFILE_FLAG=""
fi

BIN_DIR="${HOME}/.local/bin"
SYSTEMD_USER_DIR="${HOME}/.config/systemd/user"
MTLS_DIR="${ROOT_DIR}/storage/local/mtls"

mkdir -p "${BIN_DIR}"

extract_executable() {
  local target_name="$1"
  python3 -c '
import json, sys
name = sys.argv[1]
exe = None
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    msg = json.loads(line)
    if msg.get("reason") == "compiler-artifact" and msg.get("target", {}).get("name") == name and msg.get("executable"):
        exe = msg["executable"]
if not exe:
    sys.exit(1)
print(exe)
' "${target_name}"
}

echo "Building roxi-remote-commander (${PROFILE_FLAG:-debug})..."
SERVER_BIN="$(cargo build ${PROFILE_FLAG} --locked --features mcp-for-laravel-rust --bin roxi-remote-commander --message-format=json | extract_executable roxi-remote-commander)"

echo "Building roxi-agent (${PROFILE_FLAG:-debug})..."
AGENT_BIN="$(cargo build --manifest-path crates/roxi-agent/Cargo.toml ${PROFILE_FLAG} --locked --bin roxi-agent --message-format=json | extract_executable roxi-agent)"

install -m 0755 "${SERVER_BIN}" "${BIN_DIR}/roxi-remote-commander"
install -m 0755 "${AGENT_BIN}" "${BIN_DIR}/roxi-agent"
echo "Installed binaries to ${BIN_DIR}/roxi-remote-commander and ${BIN_DIR}/roxi-agent"

if [[ ! -f "${MTLS_DIR}/ca.pem" ]]; then
  bash "${ROOT_DIR}/deploy/scripts/issue-mtls.sh" "${MTLS_DIR}"
else
  openssl verify -CAfile "${MTLS_DIR}/ca.pem" "${MTLS_DIR}/server.pem" "${MTLS_DIR}/agent.pem"
fi

if mkdir -p "${SYSTEMD_USER_DIR}" 2>/dev/null && [[ -w "${SYSTEMD_USER_DIR}" ]]; then
  for unit in "${ROOT_DIR}"/deploy/systemd/roxi-*.service; do
    install -m 0644 "${unit}" "${SYSTEMD_USER_DIR}/$(basename "${unit}")"
  done
  echo "Installed systemd user units into ${SYSTEMD_USER_DIR}"
  if command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload >/dev/null 2>&1 || echo "Note: systemctl --user daemon-reload skipped (no active user D-Bus)"
  fi
fi

echo "Linux user-space installation complete."
