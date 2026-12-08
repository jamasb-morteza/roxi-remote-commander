#!/usr/bin/env python3
"""Verify native TLS end-to-end; no private keys, tokens or database mutations."""
import argparse
import hashlib
import socket
import ssl
from pathlib import Path

ISSUER = "issuer.commander.roxivia.ir"
GATEWAY = "agent.commander.roxivia.ir"


def context(root):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_3
    ctx.maximum_version = ssl.TLSVersion.TLSv1_3
    ctx.load_verify_locations(cadata=ssl.DER_cert_to_PEM_cert(root))
    return ctx


def probe(ctx, address, port, name, expected, gateway):
    with socket.create_connection((address, port), timeout=8) as raw:
        with ctx.wrap_socket(raw, server_hostname=name) as tls:
            tls.settimeout(8)
            actual = hashlib.sha256(tls.getpeercert(binary_form=True)).hexdigest()
            if actual != expected:
                raise RuntimeError(f"{name}: unexpected TLS leaf; passthrough not proven")
            if tls.version() != "TLSv1.3":
                raise RuntimeError(f"{name}: unexpected TLS version")
            if gateway:
                try:
                    tls.sendall(
                        b"GET /agent/v1/connect HTTP/1.1\r\nHost: agent.commander.roxivia.ir\r\nConnection: close\r\n\r\n"
                    )
                    tls.recv(4096)
                except ssl.SSLError as exc:
                    if exc.reason != "TLSV13_ALERT_CERTIFICATE_REQUIRED":
                        raise
                else:
                    raise RuntimeError("Gateway did not prove TLS client-certificate rejection")
                print(f"{name}: exact native TLS leaf; missing client certificate denied")
            else:
                tls.sendall(
                    b"GET /api/agent/v1/auth/identity HTTP/1.1\r\nHost: issuer.commander.roxivia.ir\r\nConnection: close\r\n\r\n"
                )
                response = bytearray()
                while len(response) <= 8192:
                    data = tls.recv(4096)
                    if not data:
                        break
                    response.extend(data)
                if not response.startswith(b"HTTP/1.1 401 ") or b'{"error":"request rejected"}' not in response:
                    raise RuntimeError("Issuer did not return the expected native unauthorized response")
                print(f"{name}: exact native TLS leaf; unauthenticated identity denied")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", required=True, type=Path)
    p.add_argument("--leaf", required=True, type=Path)
    p.add_argument("--root-sha256", required=True)
    p.add_argument("--edge", default="192.168.50.47",
                   help="Edge IP or DNS name; specify public IP when testing from outside the LAN")
    p.add_argument("--local-only", action="store_true")
    args = p.parse_args()
    root = args.root.read_bytes()
    if hashlib.sha256(root).hexdigest() != args.root_sha256.lower():
        raise RuntimeError("Root certificate differs from independently recorded CA digest")
    expected = hashlib.sha256(args.leaf.read_bytes()).hexdigest()
    ctx = context(root)
    if args.local_only:
        probe(ctx, "127.0.0.1", 18741, ISSUER, expected, False)
        probe(ctx, "127.0.0.1", 18742, GATEWAY, expected, True)
    else:
        probe(ctx, args.edge, 443, ISSUER, expected, False)
        probe(ctx, args.edge, 443, GATEWAY, expected, True)
    print("PASS: native transport identity and negative authentication checks")


if __name__ == "__main__":
    main()
