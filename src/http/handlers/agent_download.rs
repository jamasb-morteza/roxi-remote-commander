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
    let script = format!(
        r##"#!/usr/bin/env bash
# Roxi Commander Linux Agent Installer
# Usage: curl -fsSL {origin}/commander/install | bash
set -euo pipefail
umask 077

ORIGIN="{origin}"
BIN_URL="${{ORIGIN}}/downloads/{BINARY_NAME}"
SHA_URL="${{ORIGIN}}/downloads/{CHECKSUM_NAME}"
BIN_DIR="${{HOME}}/.local/bin"
STATE_DIR="${{XDG_STATE_HOME:-${{HOME}}/.local/state}}/roxi-agent"

fail() {{ printf '\033[1;31m✕ %s\033[0m\n' "$*" >&2; exit 1; }}
info() {{ printf '\033[36m•\033[0m %s\n' "$*"; }}
ok()   {{ printf '\033[1;32m✓\033[0m %s\n' "$*"; }}

[[ "$(uname -s)" == "Linux" ]] || fail "Roxi Commander currently supports Linux only (detected: $(uname -s))."
[[ "$(uname -m)" == "x86_64" ]] || fail "Unsupported architecture: $(uname -m) (only x86_64 is currently packaged)."
[[ "$EUID" -ne 0 ]] || fail "Run this installer as your normal Linux user, not as root."
[[ "${{HOME:-}}" = /* ]] || fail "HOME must be an absolute path."
command -v curl >/dev/null 2>&1 || fail "curl is required."
command -v sha256sum >/dev/null 2>&1 || fail "sha256sum is required."

printf '\n\033[1;36m▸ Roxi Commander Installer\033[0m\n'
printf '  Server: %s\n\n' "$ORIGIN"

TMPDIR="$(mktemp -d "${{TMPDIR:-/tmp}}/roxicommander-install.XXXXXX")"
trap 'rm -rf -- "$TMPDIR"' EXIT

info "Downloading verified roxicommander binary…"
curl -fsSL "$BIN_URL" -o "$TMPDIR/{BINARY_NAME}" || fail "Download failed from $BIN_URL"
curl -fsSL "$SHA_URL" -o "$TMPDIR/{CHECKSUM_NAME}" || fail "Checksum download failed from $SHA_URL"

EXPECTED="$(awk '{{print $1; exit}}' "$TMPDIR/{CHECKSUM_NAME}")"
[[ "$EXPECTED" =~ ^[a-fA-F0-9]{{64}}$ ]] || fail "Invalid SHA-256 checksum format from server."
ACTUAL="$(sha256sum "$TMPDIR/{BINARY_NAME}" | awk '{{print $1}}')"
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
install -m 0755 "$TMPDIR/{BINARY_NAME}" "$STAGED"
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
    let res = HttpResponse::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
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
