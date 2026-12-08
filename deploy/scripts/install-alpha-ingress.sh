#!/usr/bin/env bash
# Dedicated transport relays. The existing native listeners remain loopback-only.
set -Eeuo pipefail
umask 077
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
fail(){ printf '%s\n' "$*" >&2; exit 1; }
[[ $EUID == 0 ]] || fail 'Run as root on joolio-dev.'
[[ "$(hostname -s)" == joolio-dev ]] || fail 'This deployment is pinned to joolio-dev.'
[[ $# == 1 ]] || fail "Usage: $0 enable|disable|status"
units=(roxi-alpha-issuer.socket roxi-alpha-gateway.socket)
case "$1" in
  enable)
    ip -4 -o addr show | grep -Fq '192.168.50.73/' || fail 'Missing reviewed LAN address.'
    systemctl is-active --quiet roxi-managed-transport.service || fail 'Native transport not running.'
    for port in 18741 18742; do
      ss -ltnH | awk '{print $4}' | grep -Fxq "127.0.0.1:$port" || fail "Missing loopback backend $port"
    done
    [[ -d /etc/roxi && ! -L /etc/roxi ]] || fail 'Unsafe config directory.'
    nft -c -f "$ROOT/deploy/nftables/alpha-transport-ingress.nft"
    install -o root -g root -m 0600 "$ROOT/deploy/nftables/alpha-transport-ingress.nft" /etc/roxi/alpha-transport-ingress.nft
    for unit in roxi-alpha-transport-firewall.service "${units[@]}" roxi-alpha-issuer.service roxi-alpha-gateway.service; do
      install -o root -g root -m 0644 "$ROOT/deploy/systemd/$unit" "/etc/systemd/system/$unit"
    done
    systemctl daemon-reload
    systemctl restart roxi-alpha-transport-firewall.service
    nft list table inet roxi_alpha_transport >/dev/null
    # UFW is a separate firewall with a later input hook; it needs a narrow allow as well.
    if command -v ufw >/dev/null && LC_ALL=C ufw status | grep -Fxq 'Status: active'; then
      ufw allow from 192.168.50.47 to 192.168.50.73 port 18744:18745 proto tcp comment 'Roxi Alpha L4 ingress'
    fi
    systemctl enable roxi-alpha-transport-firewall.service
    systemctl enable --now "${units[@]}"
    for unit in "${units[@]}"; do systemctl is-active --quiet "$unit"; done
    echo 'LAN TLS relay sockets active; only proxy-manager is allowed.'
    ;;
  disable)
    systemctl disable --now "${units[@]}"
    systemctl stop roxi-alpha-issuer.service roxi-alpha-gateway.service
    # Keep the restrictive nft table and UFW rule; no listeners remain.
    ;;
  status)
    systemctl status --no-pager "${units[@]}"
    ;;
  *) fail 'Unknown action';;
esac
