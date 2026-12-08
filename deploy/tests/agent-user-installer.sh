#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
t="$(mktemp -d)"
trap 'rm -rf -- "$t"' EXIT
mkdir "$t/home" "$t/mock"
cat > "$t/mock/systemctl" <<'MOCK'
#!/bin/bash
printf '%s\n' "$*" >> "$TEST_LOG"
if [[ "$*" == *'is-active'* && ! -f "$TEST_STARTED" ]]; then exit 3; fi
if [[ "$*" == *'enable --now'* ]]; then touch "$TEST_STARTED"; fi
MOCK
cat > "$t/mock/loginctl" <<'MOCK'
#!/bin/bash
printf '%s\n' "$*" >> "$TEST_LOG"
MOCK
chmod +x "$t/mock/"*
printf '#!/bin/sh\nexit 0\n' > "$t/agent"
sum="$(sha256sum "$t/agent" | cut -d' ' -f1)"
export HOME="$t/home" XDG_CONFIG_HOME="$t/home/cfg" XDG_STATE_HOME="$t/home/state" TEST_LOG="$t/log" TEST_STARTED="$t/started" PATH="$t/mock:$PATH"
installer="$ROOT/deploy/scripts/install-agent-user.sh"
if "$installer" "$t/agent" "$(printf '%064d' 0)" >/dev/null 2>&1; then echo 'Wrong digest accepted'; exit 1; fi
if "$installer" "$t/agent" "$sum" --linger >/dev/null 2>&1; then echo 'Linger without explicit start accepted'; exit 1; fi
"$installer" "$t/agent" "$sum"
test ! -e "$TEST_STARTED"
test -x "$HOME/.local/bin/roxi-agent"
test -f "$XDG_CONFIG_HOME/systemd/user/roxi-agent.service"
test "$(stat -c '%a' "$XDG_STATE_HOME/roxi-agent")" = 700
"$installer" "$t/agent" "$sum" --start --linger
grep -Fx -- '--user enable --now roxi-agent.service' "$TEST_LOG"
grep -F 'enable-linger' "$TEST_LOG"
if "$installer" "$t/agent" "$sum" >/dev/null 2>&1; then echo 'Active daemon upgrade accepted'; exit 1; fi
echo INSTALLER_SMOKE_OK
