//! Self-hosted agent installer script (`/commander/install`, `/install.sh`) and verified Linux binary
//! download (`/downloads/roxicommander-linux-x86_64` + `.sha256`).
use laravel::{
    axum::body::Body,
    axum::http::{HeaderValue, Response as HttpResponse, StatusCode, header},
    http::{Request, Response},
};
use std::path::PathBuf;

const BINARY_NAME: &str = "roxicommander-linux-x86_64";
const CHECKSUM_NAME: &str = "roxicommander-linux-x86_64.sha256";

fn downloads_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join("public/downloads");
        if candidate.is_dir() {
            return candidate;
        }
    }
    PathBuf::from("public/downloads")
}

fn canonical_origin(request: &Request) -> String {
    let configured = laravel::config().app.url.trim_end_matches('/').to_string();
    if configured.starts_with("https://") {
        return configured;
    }
    let req_origin = request.origin().trim_end_matches('/').to_string();
    if req_origin.starts_with("https://") || req_origin.starts_with("http://") {
        req_origin
    } else {
        configured
    }
}

pub async fn install_script(request: Request) -> Response {
    let origin = canonical_origin(&request);
    let total_bytes = tokio::fs::metadata(downloads_dir().join(BINARY_NAME))
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    let script = format!(
        r##"#!/usr/bin/env bash
# Roxi Commander Linux Agent Installer
# Usage: curl -fsSL {origin}/commander/install | bash
set -euo pipefail
umask 077

ORIGIN="{origin}"
BIN_URL="${{ORIGIN}}/downloads/{BINARY_NAME}"
SHA_URL="${{ORIGIN}}/downloads/{CHECKSUM_NAME}"
TOTAL_BYTES={total_bytes}
BIN_DIR="${{HOME}}/.local/bin"
STATE_DIR="${{XDG_STATE_HOME:-${{HOME}}/.local/state}}/roxi-agent"

fail() {{ printf '\033[1;31m✕ %s\033[0m\n' "$*" >&2; exit 1; }}
info() {{ printf '\033[36m•\033[0m %s\n' "$*"; }}
ok()   {{ printf '\033[1;32m✓\033[0m %s\n' "$*"; }}

fmt_mb() {{
    local bytes="$1"
    local tenths=$(( (bytes * 10 + 524288) / 1048576 ))
    printf '%d.%d MB' $(( tenths / 10 )) $(( tenths % 10 ))
}}

now_ms() {{
    local ms
    ms="$(date +%s%3N 2>/dev/null || true)"
    if [[ "$ms" =~ ^[0-9]+$ ]]; then
        printf '%s' "$ms"
    else
        printf '%s000' "$(date +%s)"
    fi
}}

[[ "$(uname -s)" == "Linux" ]] || fail "Roxi Commander currently supports Linux only (detected: $(uname -s))."
[[ "$(uname -m)" == "x86_64" ]] || fail "Unsupported architecture: $(uname -m) (only x86_64 is currently packaged)."
[[ "$EUID" -ne 0 ]] || fail "Run this installer as your normal Linux user, not as root."
[[ "${{HOME:-}}" = /* ]] || fail "HOME must be absolute."
command -v curl >/dev/null 2>&1 || fail "curl is required."
command -v sha256sum >/dev/null 2>&1 || fail "sha256sum is required."

printf '\n\033[1;36m▸ Roxi Commander Installer\033[0m\n'
printf '  Server: %s\n\n' "$ORIGIN"

TMPDIR="$(mktemp -d "${{TMPDIR:-/tmp}}/roxicommander-install.XXXXXX")"
CURL_PID=""
cleanup() {{
    if [[ -n "$CURL_PID" ]]; then
        kill "$CURL_PID" 2>/dev/null || true
    fi
    rm -rf -- "$TMPDIR"
}}
trap cleanup EXIT

OUT_BIN="$TMPDIR/{BINARY_NAME}"
if [[ "$TOTAL_BYTES" -gt 0 ]]; then
    TOTAL_LABEL="$(fmt_mb "$TOTAL_BYTES")"
    info "Downloading verified roxicommander binary ($TOTAL_LABEL)…"
else
    TOTAL_LABEL=""
    info "Downloading verified roxicommander binary…"
fi

if [[ "$TOTAL_BYTES" -gt 0 && ( -t 1 || -t 2 ) ]]; then
    BAR_FULL="████████████████████████"
    BAR_EMPTY="░░░░░░░░░░░░░░░░░░░░░░░░"
    START_MS="$(now_ms)"
    curl -fsSL "$BIN_URL" -o "$OUT_BIN" 2>"$TMPDIR/curl.err" &
    CURL_PID=$!

    while kill -0 "$CURL_PID" 2>/dev/null; do
        CUR="$(stat -c%s "$OUT_BIN" 2>/dev/null || echo 0)"
        [[ "$CUR" =~ ^[0-9]+$ ]] || CUR=0
        PCT=$(( CUR * 100 / TOTAL_BYTES ))
        if (( PCT > 100 )); then PCT=100; fi
        FILLED=$(( PCT * 24 / 100 ))
        EMPTY=$(( 24 - FILLED ))

        NOW_MS="$(now_ms)"
        ELAPSED_MS=$(( NOW_MS - START_MS ))
        if [[ "$CUR" -eq 0 ]]; then
            SPEED="connecting…"
        elif [[ "$ELAPSED_MS" -gt 150 ]]; then
            BPS=$(( CUR * 1000 / ELAPSED_MS ))
            if [[ "$BPS" -ge 1048576 ]]; then
                SP_T=$(( (BPS * 10 + 524288) / 1048576 ))
                SPEED="$(printf '%d.%d MB/s' $(( SP_T / 10 )) $(( SP_T % 10 )))"
            else
                SPEED="$(( BPS / 1024 )) KB/s"
            fi
        else
            SPEED="starting…"
        fi

        printf '\r\033[2K  \033[36m[%s\033[2m%s\033[0m\033[36m]\033[0m %3d%% · %s / %s · %s' \
            "${{BAR_FULL:0:FILLED}}" "${{BAR_EMPTY:0:EMPTY}}" "$PCT" "$(fmt_mb "$CUR")" "$TOTAL_LABEL" "$SPEED"
        sleep 0.15
    done

    RC=0
    wait "$CURL_PID" || RC=$?
    CURL_PID=""
    printf '\r\033[2K'
    if [[ "$RC" -ne 0 ]]; then
        [[ -s "$TMPDIR/curl.err" ]] && cat "$TMPDIR/curl.err" >&2
        fail "Download failed from $BIN_URL"
    fi
    FINAL_BYTES="$(stat -c%s "$OUT_BIN" 2>/dev/null || echo "$TOTAL_BYTES")"
    ok "Downloaded roxicommander ($(fmt_mb "$FINAL_BYTES"))"
elif [[ -t 2 ]]; then
    curl -fL "$BIN_URL" -o "$OUT_BIN" || fail "Download failed from $BIN_URL"
    ok "Downloaded roxicommander"
else
    curl -fsSL "$BIN_URL" -o "$OUT_BIN" || fail "Download failed from $BIN_URL"
    ok "Downloaded roxicommander"
fi

curl -fsSL "$SHA_URL" -o "$TMPDIR/{CHECKSUM_NAME}" || fail "Checksum download failed from $SHA_URL"

EXPECTED="$(awk '{{print $1; exit}}' "$TMPDIR/{CHECKSUM_NAME}")"
[[ "$EXPECTED" =~ ^[a-fA-F0-9]{{64}}$ ]] || fail "Invalid SHA-256 checksum format from server."
ACTUAL="$(sha256sum "$OUT_BIN" | awk '{{print $1}}')"
[[ "${{ACTUAL,,}}" == "${{EXPECTED,,}}" ]] || fail "SHA-256 mismatch! Expected $EXPECTED, got $ACTUAL"
ok "SHA-256 checksum verified"

mkdir -p "$BIN_DIR" "$STATE_DIR"
chmod 0700 "$STATE_DIR"

WAS_RUNNING=false
if command -v systemctl >/dev/null 2>&1 && systemctl --user is-active --quiet roxi-agent.service 2>/dev/null; then
    WAS_RUNNING=true
    info "Pausing running background worker for clean upgrade…"
    systemctl --user stop roxi-agent.service
fi

STAGED="$(mktemp "$BIN_DIR/.roxi-agent.XXXXXXXX")"
install -m 0755 "$OUT_BIN" "$STAGED"
mv -T -- "$STAGED" "$BIN_DIR/roxi-agent"
ln -sfn roxi-agent "$BIN_DIR/roxicommander"
ok "Installed $BIN_DIR/roxicommander"

# Ensure ~/.local/bin is in PATH for future shells
if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
    export PATH="$BIN_DIR:$PATH"
    for rc in "$HOME/.bashrc" "$HOME/.zshrc"; do
        if [[ -f "$rc" ]] && ! grep -Fq '.local/bin' "$rc"; then
            printf '\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "$rc"
            info "Added ~/.local/bin to $rc"
        fi
    done
fi

HAS_PROFILES=false
if [[ -d "$STATE_DIR/profiles" ]] && [[ -n "$(ls -A "$STATE_DIR/profiles" 2>/dev/null)" ]]; then
    HAS_PROFILES=true
fi

if "$WAS_RUNNING"; then
    "$BIN_DIR/roxicommander" start
    ok "Upgrade complete! Run 'roxicommander status' anytime."
    exit 0
fi

if [[ "${{ROXICOMMANDER_NO_SETUP:-0}}" == "1" ]] || "$HAS_PROFILES"; then
    ok "Ready! Run 'roxicommander' to open the interactive menu."
    exit 0
fi

if [[ -r /dev/tty && -w /dev/tty ]]; then
    exec "$BIN_DIR/roxicommander" setup "$ORIGIN" < /dev/tty
else
    printf '\nRun \033[1;32mroxicommander setup\033[0m in your terminal to connect this computer.\n'
fi
"##
    );

    let res = HttpResponse::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/x-shellscript; charset=utf-8"),
        )
        .header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
        .header("x-content-type-options", HeaderValue::from_static("nosniff"))
        .body(Body::from(script))
        .expect("install script response");
    Response::from_http(res)
}

pub async fn agent_binary() -> Response {
    let path = downloads_dir().join(BINARY_NAME);
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return Response::new("Agent binary not bundled in this release.").with_status(404);
    };
    let len = bytes.len().to_string();
    let res = HttpResponse::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        )
        .header(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&len).expect("valid content-length"),
        )
        .header(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"roxicommander-linux-x86_64\""),
        )
        .header(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=300"))
        .header("x-content-type-options", HeaderValue::from_static("nosniff"))
        .body(Body::from(bytes))
        .expect("binary response");
    Response::from_http(res)
}

pub async fn agent_checksum() -> Response {
    let path = downloads_dir().join(CHECKSUM_NAME);
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return Response::new("Agent checksum not bundled in this release.").with_status(404);
    };
    let res = HttpResponse::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        )
        .header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
        .header("x-content-type-options", HeaderValue::from_static("nosniff"))
        .body(Body::from(bytes))
        .expect("checksum response");
    Response::from_http(res)
}
