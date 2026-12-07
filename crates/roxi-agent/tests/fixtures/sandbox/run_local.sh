#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
agent="$here/../../../target/debug/roxi-agent"
if [[ $(id -u) == 0 ]]; then echo 'Rootless required' >&2; exit 1; fi
qa=$(mktemp -d /tmp/roxi-local-runner.XXXXXX)
image="localhost/roxi-local-runner-$(date +%s)-$$:fixture"
cleanup(){ podman image rm "$image" >/dev/null 2>&1 || true; rm -rf -- "$qa"; }
trap cleanup EXIT
mkdir "$qa/image" "$qa/workspace"
printf 'fixture\n' > "$qa/workspace/visible.txt"
printf 'private\n' > "$qa/private.txt"
rustc --edition=2024 -C opt-level=s -C strip=symbols -C target-feature=+crt-static "$here/runner_probe.rs" -o "$qa/image/probe"
printf 'FROM scratch\nCOPY probe /probe\nENTRYPOINT ["/probe"]\n' > "$qa/image/Containerfile"
podman build --pull=never --network=none --layers=false --tag "$image" "$qa/image" >/dev/null
id=$(podman image inspect --format '{{.Id}}' "$image")
[[ "$id" == sha256:* ]] || id="sha256:$id"
"$agent" run-sandbox-local "$qa/workspace" "$id" 10 /probe > "$qa/ok.json"
if "$agent" run-sandbox-local "$qa/workspace" "$id" 10 /probe fail > "$qa/fail.json"; then exit 1; fi
"$agent" run-sandbox-local "$qa/workspace" "$id" 10 /probe large > "$qa/large.json"
if "$agent" run-sandbox-local "$qa/workspace" "$id" 1 /probe timeout > "$qa/timeout.json"; then exit 1; fi
python3 - "$qa" <<'PY'
import json,sys
from pathlib import Path
p=Path(sys.argv[1]); load=lambda n:json.loads((p/(n+'.json')).read_text())
a=load('ok');assert a['exit_code']==0 and 'PASS actual sandbox runner' in a['stdout'];assert not a['io_limit_verified'];print('PASS workspace/network/CPU/RAM/pid isolation pilot')
a=load('fail');assert a['exit_code']==7 and 'fixture failure' in a['stderr'];print('PASS nonzero exit and stderr')
a=load('large');assert a['exit_code']==0 and a['truncated'] and len(a['stdout'])==32768;print('PASS bounded stdout')
a=load('timeout');assert a['exit_code']!=0 and a['elapsed_ms']<12000;print('PASS bounded runtime, exit',a['exit_code'],'wall ms',a['elapsed_ms'])
assert not (p/'workspace/no.txt').exists()
PY
if podman ps -a --format '{{.Names}}' | grep -q '^roxi-local-pilot-'; then echo 'Pilot containers remain; inspect them' >&2; exit 1; fi
printf 'PASS transient container cleanup\n'
