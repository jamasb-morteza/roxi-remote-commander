# ALPHA-06B.3c.2b.2a — Combined rootless application and transport topology

Accepted on joolio-dev for disposable staging on 2026-12-12.
The parent ALPHA-06B.3c.2b.2 remains open. Production activation is not authorized.

## Reproduce

```sh
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_live
```

The combined mode requires the existing restricted-runtime harness, exactly
one workload per invocation, PostgreSQL 18, rootless Podman 4.9+, delegated
cgroup v2 controllers, local compiler tools and the built frontend. The
offline service image uses the QA binary, required libraries, BusyBox,
time-zone data and frontend assets. It contains no actual credentials.
Per-run containers, secret objects, image and database are disposable.
The separate native and application-only QA modes are retained.

## Observed acceptance

- All 47 migrations passed. Six live containers used distinct host UIDs
  (165636, 166660, 167684, 168708, 169732, 170756, assigned dynamically).
  Issuer, Gateway, Web, MCP, Worker and Scheduler ran concurrently.
- For each service, actual cgroup memory.max=402653184 bytes,
  memory.swap.max=0, pids.max=96 and one logical CPU quota were verified.
  Each service ran as container UID 100 in an automatic user namespace,
  with private PID/IPC, read-only application root, zero effective
  capabilities, NoNewPrivs and no mounted host project or runtime socket.
- The six role-specific database URL/app-key files were mounted 0400.
  Only Gateway received the operational-job URL; only Issuer received
  the intermediate signer. Issuer initialized its owned 0700 directory
  in a bounded private tmpfs and copied the certificate material as 0400
  files; the existing strict NativeIssuer ownership/permission check
  remained active. Root key was not mounted. Podman 4.9 does not accept
  uid/gid tmpfs mount options; creating the private child inside the
  container avoids changing ownership checks or host permissions.
- Seven database identities were evidenced by actual session_user
  triggers, covering issuance/credentials, gateway sessions, OAuth
  grant, MCP process request, claim/GO/output/receipt, native queue
  insert/update/delete and expired challenge deletion.
- Real HTTPS login/consent/PKCE, managed mTLS Agent, signed GO and
  Make/GCC build and test in the actual offline sandbox passed.
  Terminal exit, stdout/stderr via independent MCP, local receipt,
  request quota, restart/reconciliation and sandbox cleanup matched.
- Native queue:work and schedule:work ran concurrently with the other
  services. The already-running Worker completed the diagnostic job;
  the Scheduler executed the credential prune command in its container.
- Web, MCP, Issuer and Gateway explicitly handled SIGTERM and exited
  code zero after the acceptance workload was drained. Transport stop
  cancels the listener future; it is not proof of safe active-job drain.
  Five-role revoke/regrant preserved exact ACL and job/event/quota
  history, then retired the roles again.
- The completed combined run returned exit code 0. No combined fixture
  containers, secrets, images or private QA listeners remained afterward.

## Remaining boundaries

The shared DB still binds to host loopback and all service containers
use host networking. This is not a network-isolation claim. The four
listeners mount separate copies of the disposable test TLS leaf/key;
they are not distinct production TLS identities. Gateway uses two
independent restricted DB pools inside one OS process, not a separate
job service process. The fixture operator and host owner are trusted.
The 384 MiB/one CPU/96 PID ceilings are QA choices, not measured
production sizing. The full application admin/retention matrix, real
reverse-proxy ingress with authenticated backends, network boundary,
active-job transport drain and actual Hub binary rollback remain open.
The previous archived Agent acceptance is not a Hub downgrade test.

No production service, database, systemd unit or laptop checkout changed.
