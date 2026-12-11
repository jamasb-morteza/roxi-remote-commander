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
bin="$HOME/.local/bin/roxi-agent"
unit="$XDG_CONFIG_HOME/systemd/user/roxi-agent.service"
state="$XDG_STATE_HOME/roxi-agent"
test -x "$bin"
test -f "$unit"
test "$(stat -c '%a' "$state")" = 700
cmp "$t/agent" "$bin"
cmp "$ROOT/deploy/systemd/roxi-agent.service" "$unit"
"$installer" "$t/agent" "$sum" --start --linger
grep -Fx -- '--user enable --now roxi-agent.service' "$TEST_LOG"
grep -F 'enable-linger' "$TEST_LOG"
printf '#!/bin/sh\n# version 2\nexit 0\n' > "$t/agent-v2"
sum_v2="$(sha256sum "$t/agent-v2" | cut -d' ' -f1)"
printf 'enrolled state fixture\n' > "$t/state-expected"
install -m 0600 "$t/state-expected" "$state/enrolled-fixture"
if "$installer" "$t/agent-v2" "$sum_v2" >/dev/null 2>&1; then echo 'Active daemon upgrade accepted'; exit 1; fi
cmp "$t/agent" "$bin"
rm -- "$TEST_STARTED" # Simulate the operator stopping the mocked daemon.
if "$installer" "$t/agent-v2" "$sum" >/dev/null 2>&1; then echo 'Invalid upgrade digest accepted'; exit 1; fi
cmp "$t/agent" "$bin"
"$installer" "$t/agent-v2" "$sum_v2"
test ! -e "$TEST_STARTED"
cmp "$t/agent-v2" "$bin"
cmp "$t/state-expected" "$state/enrolled-fixture"

# Manual rollback uses the existing installer and the previously reviewed artifact.
"$installer" "$t/agent" "$sum"
test ! -e "$TEST_STARTED"
cmp "$t/agent" "$bin"
cmp "$ROOT/deploy/systemd/roxi-agent.service" "$unit"
cmp "$t/state-expected" "$state/enrolled-fixture"
test "$(stat -c '%a' "$state/enrolled-fixture")" = 600
echo INSTALLER_SMOKE_OK
