#!/usr/bin/env bash
set -Eeuo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="${ROXI_TEST_ENV_FILE:-${ROOT_DIR}/.env.testing}"

if [[ ! -f "${ENV_FILE}" ]]; then
    echo "Missing ${ENV_FILE}. Copy .env.testing.example to .env.testing and set the local test role password." >&2
    exit 2
fi

set -a
# shellcheck disable=SC1090
source "${ENV_FILE}"
set +a

if [[ "${APP_ENV:-}" != "testing" || "${DB_CONNECTION:-}" != "postgres" ]]; then
    echo "Refusing to run: APP_ENV=testing and DB_CONNECTION=postgres are required." >&2
    exit 2
fi

if [[ ! "${DATABASE_URL:-}" =~ ^postgres://roxi_test:[[:alnum:]]+@127\.0\.0\.1:16432/roxi_remote_commander_testing$ ]]; then
    echo "Refusing to run: DATABASE_URL must target roxi_test@127.0.0.1:16432/roxi_remote_commander_testing." >&2
    exit 2
fi

if [[ -n "${DB_WRITE_URL:-}" || -n "${DB_READ_HOSTS:-}" || "${LARAVEL_CLOUD:-false}" == "true" ]]; then
    echo "Refusing to run: database routing overrides are not allowed in the isolated test environment." >&2
    exit 2
fi

if ! command -v psql >/dev/null 2>&1; then
    echo "PostgreSQL client (psql) is required." >&2
    exit 2
fi

export PGCONNECT_TIMEOUT="${PGCONNECT_TIMEOUT:-5}"
target="$(psql "${DATABASE_URL}" -XAtq -v ON_ERROR_STOP=1 -c "SELECT current_database() || '|' || current_user || '|' || inet_server_port();")"
if [[ "${target}" != "roxi_remote_commander_testing|roxi_test|16432" ]]; then
    echo "Refusing to run: connected PostgreSQL target did not match the isolated test database." >&2
    exit 2
fi

printf 'Running integration tests against isolated PostgreSQL: %s\n' "${target}"
cd "${ROOT_DIR}"
exec cargo test --locked -j "${CARGO_BUILD_JOBS:-2}" --features mcp-for-laravel-rust "$@"
