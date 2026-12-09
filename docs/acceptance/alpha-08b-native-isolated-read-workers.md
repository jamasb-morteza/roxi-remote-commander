# ALPHA-08B — native isolated read/search workers

## Scope

The bounded ReadFile/SearchFiles operations now have an explicitly selected Linux native subprocess backend in the durable scoped execution supervisor. The standard daemon, legacy read pilot and production mTLS listener are unchanged. This is a fixed trusted native worker, not a sandbox for arbitrary executables or shell commands. The existing rootless Podman local operator pilot remains separate.

## Architecture and enforcement

- The local owner selects a trusted executable. It must be an absolute canonical path, owned by root or the current UID, executable and not group/other writable. Ancestor directory ownership and write permissions are checked (root-owned sticky temporary directory allowed). The executable is checked again before spawn. Same UID and root remain trusted.
- The supervisor retains the authorized profile/project/workspace grant, journal, fair admission and lease. It transfers only the bounded typed operation, expected device/inode/mount ID, pinned directory descriptor and the existing Store lock descriptor over a private framed Unix socket. No credentials, key files, journal FD, server path or arbitrary executable are sent to the worker.
- Each worker starts in a uniquely named user systemd scope with CPUQuota=25%, MemoryMax=128 MiB, MemorySwapMax=0, TasksMax=16, RuntimeMaxSec=10 seconds, control-group termination. A shorter lease or local authority expiry still applies. The worker reports its limits before executing; the parent independently reads the exact PID membership, CPU/memory/swap/PID settings, NoNewPrivs and seccomp state from the kernel. The verified systemd scope path is specific to the expected user manager topology.
- The single-threaded worker receives the directory FD, verifies identity, restricts file reads to that directory with Landlock ABI >=4, grants no write/execute rights, and denies TCP connect/bind. A narrow x86_64 seccomp syscall allowlist denies creating sockets, processes, executables and other unneeded syscalls. Writes are allowed only on the inherited connected result FD. Core dumps are disabled. Existing openat2 path resolution, file bounds, symlink/hardlink/special-file checks and receipt bounds remain in effect. Landlock is not a guarantee of hiding all filesystem metadata; no arbitrary-code isolation claim is made.
- Only after successful confinement probes, parent-side verification and another local authority check is GO sent. Failure never falls back to in-process execution in isolated mode. The parent limits request/response frame size; output is never executed. Evidence logs contain scoped IDs, PID and limits, not result data.
- Cancellation or timeout kills the exact child and waits for reaping. The parent checks that the expected scope is empty or removed before success/slot reuse. Uncertain cleanup fences the native backend. A process in uninterruptible kernel I/O is not guaranteed to terminate within the deadline; the owner waits rather than treating a signal as termination.
- Parent-death SIGKILL is established before exec and rechecked by the worker. The transferred Store flock shares the parent's open file description and is retained until kernel process exit. A new Store owner cannot acquire it prematurely. Existing durable journal recovery converts an ambiguous running job to unknown; it is never replayed automatically. This is per Store, not a host-wide scheduler across installations.
- The isolated supervisor retains two worker slots; admission uses 2 GiB state disk reserve and 768 MiB available host memory (512 MiB reserve plus two 128 MiB workers). Per-profile/project/actor caps and pinned overlap leases remain active. I/O, persistent quota, cross-installation budgets and full per-worker telemetry remain open.

## Explicit QA usage

Normal daemon and legacy explicit read modes remain available for compatibility. Isolated mode is opt-in and fails closed when prerequisites fail. Use a locally reviewed non-group-writable Agent executable, unprivileged UID, active systemd user manager, delegated cpu/memory/pids, Linux x86_64 and Landlock ABI >=4. The managed read pilot still requires loopback HTTPS and explicit owner consent; this does not enable production job dispatch.

```bash
roxi-agent daemon-read-pilot-isolated DIR
roxi-agent run-read-intent-isolated DIR PROFILE_ID JOB_ID ROOT
```

Reproduce the explicit runtime acceptance in a development environment:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --manifest-path crates/roxi-agent/Cargo.toml --locked -j 2
qa=$(mktemp -d /tmp/roxi-native-read-qa.XXXXXXXX)
trap 'rm -rf -- "$qa"' EXIT
install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
cargo test --manifest-path crates/roxi-agent/Cargo.toml --locked --lib process::read_worker::tests::native_ -j 2 -- --ignored --skip native_crash_helper --test-threads=1 --nocapture
cargo test --manifest-path crates/roxi-agent/Cargo.toml --locked --test native_read_worker -j 2 -- --ignored --nocapture
cargo test --locked --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -j 2 -- --nocapture
```

## Evidence on joolio-dev

- Actual Linux 6.8.0-142-generic, cgroup v2, unprivileged UID 1001, delegated cpu/memory/pids, Landlock ABI 4. No io controller delegated.
- 54 regular Agent tests passed. Hardware-dependent ignored tests were run separately. The descriptor channel test verified that a received flock prevents a second Store open after dropping the original owner.
- Three real native fault tests passed: two simultaneously live scopes with independent cancellation; workspace rename/replacement after handshake still reads the pinned original inode; actual owner SIGKILL while the worker waits for GO, verified empty scope, Store reopen and durable unknown recovery without any receipt or retry.
- Real isolated Supervisor test passed: independent Profile/Project read and search, two admitted workers, two distinct cgroups, kernel CPU max 25000/100000, memory max 134217728, swap max 0, pids max 16, denial probes succeeded. Result contents matched the approved workspaces.
- All 22 normal server/protocol/workspace regression tests passed. Real managed issuer/Gateway/PostgreSQL integration with opt-in isolated Daemon passed (22.06 s). Logs recorded two verified native workers for distinct jobs and profiles. Existing local consent, receipt reconciliation, authorization and managed credential lifecycle scenarios passed. This is the isolated test environment, not public production acceptance.
- A first integration fixture path was rejected by the executable directory guard; using a private /tmp directory fixed the fixture without loosening the guard. Earlier implementation-only compile issues were fixed before running acceptance.

## Remaining gates

No delegated I/O controller or persistent storage quota has been established. ALPHA-08C remains open. ALPHA-08D must measure fair admission/latency/overhead and exercise actual in-flight stalled-worker and revocation faults, including uninterruptible I/O limitations. The crash and cancellation fault tests above deliberately hold the workers at the pre-GO handshake, not during arbitrary disk I/O. Native worker resource settings were read back from the kernel; the bounded stress/enforcement evidence in ALPHA-08A was for Podman, not a native stress workload. Persistent resource telemetry, independent installations and external multi-account acceptance are still open. No production migration, restart, role change or remote execution activation performed.
