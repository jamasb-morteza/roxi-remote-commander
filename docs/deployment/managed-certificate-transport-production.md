# RC-04C.2e.2 — Production PKI and managed transport deployment

## Implemented
- Rust issuer validates a path-length-zero Intermediate CA; online service never needs the offline Root private key.
- Native HTTPS issuer and mTLS WebSocket gateway run separately from the normal web process.
- Listeners bind only to loopback 127.0.0.1:18741 and 127.0.0.1:18742.
- Production is fail-closed: APP_ENV=production AND ROXI_MANAGED_TRANSPORT_ENABLED=1.
- Development remains APP_ENV=local; production transport is not enabled here.
- The web app can expose owner approval/revocation only when explicitly enabled; it never receives CA private keys.
- A separate PostgreSQL runtime role, dedicated OS account and sandboxed systemd unit are provided.

## Offline Root CA ceremony
The Root private key MUST be generated and retained on a separate offline machine or hardware-backed key store. Never create or copy root.key onto the transport host.

On the offline CA machine:

~~~bash
./deploy/scripts/create-offline-root-ca.sh ./roxi-root-ca
~~~

The script generates a passphrase-encrypted P-384 key, a critical CA:TRUE/pathLen:1 Root certificate, verifies it, and prints its SHA-256 fingerprint. OpenSSL prompts for the Root-key passphrase; retain it under the offline key-custody policy.

Keep root.key offline, encrypted and backed up under the organization's key-custody policy. Only root.der is distributed.

## Intermediate CA generation and signing
Run the installer in prepare mode. On the transport host, create the intermediate key and CSR as roxi-transport:

~~~bash
sudo -u roxi-transport bash -c '
  umask 077
  cd /var/lib/roxi-transport/issuer
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out issuer.key
  openssl req -new -key issuer.key -subj "/CN=Roxi Online Device Issuer" -out issuer.csr
  openssl pkcs8 -topk8 -nocrypt -in issuer.key -outform DER -out issuer.pkcs8
  chmod 0600 issuer.key issuer.pkcs8 issuer.csr
'
~~~

Transfer only issuer.csr to the offline CA. Review the CSR and sign it with these critical extensions:

~~~ini
basicConstraints=critical,CA:TRUE,pathlen:0
keyUsage=critical,keyCertSign,cRLSign
subjectKeyIdentifier=hash
authorityKeyIdentifier=keyid,issuer
~~~

Return issuer.pem and the public Root certificate to the transport host. The repository now includes a repeatable CSR ceremony:

On the transport host, as the dedicated service account:
~~~bash
sudo -u roxi-transport /opt/roxi-remote-commander/deploy/scripts/prepare-managed-transport-csrs.sh
sha256sum /var/lib/roxi-transport/issuer/issuer.csr /var/lib/roxi-transport/tls/server.csr
~~~

Transfer ONLY those two CSR files and their independently recorded SHA-256 digests to the offline Root CA machine. The private keys remain on the transport host. On the offline machine, sign the exact reviewed CSR snapshots (the script ignores all requested extensions and applies fixed policy):
~~~bash
./sign-managed-transport-csr-offline.sh root.pem root.key issuer.csr intermediate issuer.example.com agent.example.com <ISSUER_CSR_SHA256> > issuer.pem
./sign-managed-transport-csr-offline.sh root.pem root.key server.csr server issuer.example.com agent.example.com <SERVER_CSR_SHA256> > server.pem
~~~

Return issuer.pem, server.pem and the public root.pem to the transport host. Keep the managed transport service stopped and install the certificates through the validating helper:
~~~bash
sudo /opt/roxi-remote-commander/deploy/scripts/install-managed-transport-pki.sh root.pem issuer.pem server.pem
~~~
The helper converts PEM to DER, verifies the chain and both SANs, checks the public/private key pairs, enforces ownership/modes, and atomically installs only public certificates. It never accepts or copies root.key.

The online installer validates the Root self-signature and CA usage, the Intermediate signature/pathLen/key usage, both DNS SANs on the server leaf, serverAuth EKU, certificate validity, and both certificate/private-key pairs before it can start the service.

- issuer directory: owner roxi-transport, mode 0700
- tls directory: owner roxi-transport, mode 0700
- root.der, issuer.der and server.der: mode 0644
- issuer.pkcs8 and server.pkcs8: mode 0600

The online service must never receive root.key.

### Server identity renewal
The offline Root intentionally does not auto-sign server identities. Renew the 90-day server leaf before its seven-day activation safety window:
1. As roxi-transport, run deploy/scripts/prepare-managed-transport-server-rotation.sh. This creates server-next.key/server-next.pkcs8/server-next.csr without touching the active key.
2. Transfer only server-next.csr and its SHA-256 digest to the offline Root CA. Sign it with sign-managed-transport-csr-offline.sh using the server type and the same two DNS SANs.
3. Stop roxi-managed-transport.service, then as root run install-managed-transport-pki.sh --rotate-server root.pem issuer.pem new-server.pem. It verifies the replacement key pair and swaps the server key and leaf; it refuses to change a running service.
4. Run install-managed-transport.sh --activate to verify the release binary and start the service again.

## TLS server identity
server.der must be a server-auth leaf signed by the offline Root, with SAN entries for the exact issuer and agent DNS names, serverAuth EKU and appropriate keyUsage. The corresponding PKCS#8 key is server.pkcs8, owned by roxi-transport, mode 0600. Install both in /var/lib/roxi-transport/tls. server-chain.der is optional and the current loader accepts one additional DER certificate only.

Before activation, verify:
- openssl verify validates the Intermediate against the offline Root.
- openssl x509 -checkend 604800 succeeds for Intermediate and server certificates.
- Intermediate has critical CA:TRUE,pathlen:0 and keyCertSign.
- server SAN matches configured DNS names.
- private keys match their certificates.
- Agent trust anchor is the exact Root certificate fingerprint.

## PostgreSQL isolation
Apply deploy/sql/managed-transport-role.sql as a DBA. It creates roxi_transport with no superuser, no database/role creation, no DDL, no DELETE and a bounded connection count. Supply a strong password at the interactive psql password prompt and put its URL-encoded value in the protected environment file.

The normal web/migration role remains separate and retains privileges for owner approvals, audit records and migrations. The transport role has only runtime grants needed for certificate issuance, challenges, credentials and device sessions.

## TLS ingress requirement — critical
The application derives the peer certificate fingerprint from the TLS session itself. External ingress MUST be Layer-4 TCP/TLS passthrough (SNI routing is acceptable) to the loopback listeners. Do not terminate TLS at Caddy, Nginx, a load balancer or CDN and forward HTTP headers; forwarded client-certificate headers are not trusted.

Publish two DNS names, for example issuer.example.invalid and agent.example.invalid, and route TLS streams to:
- issuer HTTPS: 127.0.0.1:18741
- mTLS WebSocket: 127.0.0.1:18742

A same-host HAProxy TCP/SNI passthrough example is provided at deploy/haproxy/managed-transport-tls-passthrough.cfg.example. It does not terminate TLS or inspect HTTP. Bind it only on a dedicated edge IP/listener; it cannot share the same IP:443 socket with the existing Caddy HTTP listener. If Caddy must remain the public :443 owner, use a reviewed Caddy Layer-4 build/module or a separate edge listener/host. A normal HTTP reverse_proxy is not compatible with device mTLS.

The server certificate SAN must include both names. Expose only the selected public TLS entry point; loopback ports must not be externally reachable. Validate TLS 1.3, WebSocket upgrade and client-certificate forwarding from an external network before activation.

## Activation
1. Provision the offline Root and sign the Intermediate and server leaf using the CSR ceremony above.
2. Apply deploy/sql/managed-transport-role.sql as a PostgreSQL DBA. Use a dedicated production database and the restricted roxi_transport role; do not reuse the web/migration role.
3. Configure the production web app with APP_ENV=production, APP_DEBUG=false and ROXI_MANAGED_TRANSPORT_ENABLED=1. The web process needs the switch for owner approval/revocation routes, but must never receive issuer or TLS private keys.
4. On the transport host, run deploy/scripts/install-managed-transport.sh --prepare as root. Configure /etc/roxi/managed-transport.env with a real 32-byte Laravel APP_KEY, URL-encoded restricted DATABASE_URL, production DNS names and the explicit managed transport switch. Keep the file root:roxi-transport mode 0640.
5. Run deploy/scripts/install-managed-transport-pki.sh root.pem issuer.pem server.pem as root. This verifies the offline Root, pathLen-zero Intermediate, both server DNS SANs, serverAuth EKU, expiry and key matches, then atomically installs only public DER certificates. It refuses to run while the service is active and never accepts a Root private key.
6. Build the production binary with the repository's Cargo build-dir and pass its exact path explicitly (do not assume target/release):
~~~bash
CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 cargo build --release --locked --features mcp-for-laravel-rust --bin roxi-remote-commander
sudo /opt/roxi-remote-commander/deploy/scripts/install-managed-transport.sh --activate
~~~
7. Configure reviewed Layer-4 TLS-passthrough ingress and DNS. Only the public TLS entry point is exposed; the service listeners remain loopback-only.
8. Verify service status, loopback listeners, TLS 1.3, client-certificate rejection/acceptance, owner approval, renewal, revocation and external reconnect.
9. Keep remote execution disabled until independent execution sandbox and approval gates are released.

## Current deployment boundary

2026-12-08: The operator provisioned the dedicated production database on PostgreSQL port 5432 (separate from the development instance on 16432), applied all 16 migrations, granted the restricted transport role, installed the offline-signed PKI, configured the service environment and activated the unit. Both loopback listeners opened. The initial startup failed because Laravel attempted to read the development .env from the project directory. A systemd drop-in setting WorkingDirectory=/var/lib/roxi-transport fixed startup; the unit template now includes that setting directly. Keep the development .env private. Local TLS 1.3 server identity validation succeeded for both production DNS names. External ingress, production web deployment, authenticated agent enrollment/renewal/revocation and multi-profile soak acceptance remain outstanding. Remote execution remains disabled.
