#!/usr/bin/env bash
# Install only the reviewed Linux agent, never the development server or any CA keys.
set -euo pipefail
umask 077
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fail(){ printf 'Agent installer: %s\n' "$*" >&2; exit 1; }
[[ "$(uname -s)" == Linux && "$EUID" != 0 ]] || fail "Run as the intended non-root Linux account."
[[ "$HOME" = /* ]] || fail "HOME must be absolute."
usage(){ echo "Usage: $0 --build | BINARY SHA256 [--start] [--linger]"; }
[[ $# -gt 0 ]] || { usage; exit 2; }
build=false; start=false; linger=false
if [[ "$1" == --build ]]; then
    build=true; shift
else
    [[ $# -ge 2 ]] || { usage; exit 2; }
    source_bin="$1"; expected="$2"; shift 2
    [[ -f "$source_bin" && ! -L "$source_bin" && "$expected" =~ ^[a-fA-F0-9]{64}$ ]] || fail "Supply a regular reviewed binary and expected SHA-256."
    [[ "$(sha256sum "$source_bin" | cut -d' ' -f1)" == "${expected,,}" ]] || fail "Binary checksum mismatch."
fi
while [[ $# -gt 0 ]]; do
    case "$1" in
        --start) start=true;;
        --linger) linger=true;;
        *) usage; exit 2;;
    esac
    shift
done
if "$linger" && ! "$start"; then fail "--linger requires --start."; fi
command -v systemctl >/dev/null || fail "systemd is required."
if systemctl --user is-active --quiet roxi-agent.service; then
    fail "Agent is running; stop it explicitly before upgrading. Enrollment can run alongside the installed daemon."
fi
if "$build"; then
    command -v cargo >/dev/null || fail "Cargo is required for --build."
    source_bin="$(cd "$ROOT" && cargo build --release --locked --manifest-path crates/roxi-agent/Cargo.toml --bin roxi-agent --message-format=json | python3 -c '
import json,sys
exe=None
for line in sys.stdin:
    if line.startswith("{"):
        msg=json.loads(line)
        if msg.get("reason")=="compiler-artifact" and msg.get("target",{}).get("name")=="roxi-agent" and msg.get("executable"):
            exe=msg["executable"]
if not exe: sys.exit(1)
print(exe)
')"
    [[ -f "$source_bin" && ! -L "$source_bin" ]] || fail "Build did not produce a regular executable."
    expected="$(sha256sum "$source_bin" | cut -d' ' -f1)"
fi
bin_dir="$HOME/.local/bin"
unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/roxi-agent"
for dir in "$bin_dir" "$unit_dir" "$state_dir"; do
    [[ "$dir" = /* ]] || fail "XDG paths must be absolute."
    mkdir -p "$dir"
    [[ -d "$dir" && ! -L "$dir" && -O "$dir" ]] || fail "Unsafe directory: $dir"
done
chmod 0700 "$state_dir"
staged_bin="$(mktemp "$bin_dir/.roxi-agent.XXXXXXXX")"
staged_unit="$(mktemp "$unit_dir/.roxi-agent.XXXXXXXX")"
trap 'rm -f -- "$staged_bin" "$staged_unit"' EXIT
install -m 0755 "$source_bin" "$staged_bin"
[[ "$(sha256sum "$staged_bin" | cut -d' ' -f1)" == "${expected,,}" ]] || fail "Staged binary checksum mismatch."
install -m 0644 "$ROOT/deploy/systemd/roxi-agent.service" "$staged_unit"
mv -T -- "$staged_bin" "$bin_dir/roxi-agent"
mv -T -- "$staged_unit" "$unit_dir/roxi-agent.service"
if "$start"; then
    systemctl --user daemon-reload || fail "Cannot reach user systemd manager."
    if "$linger"; then loginctl enable-linger "$(id -un)" || fail "Linger not enabled; run loginctl enable-linger as an authorized operator."; fi
    systemctl --user enable --now roxi-agent.service
    systemctl --user is-active --quiet roxi-agent.service || fail "Service did not start."
else
    echo "Installed without starting. Run: systemctl --user daemon-reload && systemctl --user enable --now roxi-agent.service"
fi
printf 'Agent installed: %s\nState: %s\n' "$bin_dir/roxi-agent" "$state_dir"
printf 'Enroll: %q connect %q https://commander.roxivia.ir "My device"\n' "$bin_dir/roxi-agent" "$state_dir"
printf 'Enable after enrollment: %q connect-profile %q PROFILE_ID\n' "$bin_dir/roxi-agent" "$state_dir"
