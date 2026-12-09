# ALPHA-08A — bounded rootless worker lifecycle

## Boundary

This milestone strengthens the existing **local operator** Podman runner. It does not expose execution to MCP, the managed Gateway or the production Daemon, and does not replace the in-process read supervisor. Host container configuration and the locally selected immutable image are trusted. A read-only bind is not an OS-level proof of the approved workspace inode across rename races. No persistent writes or network access are enabled.

## Implemented

- Explicit rootless/systemd/cgroup-v2 preflight, CPU/memory/PID delegation checks, 2 GiB free on both workspace and container graph storage, and 512 MiB host memory reserve plus two 128 MiB worker budgets. These are admission checks, not host-wide guarantees across unrelated programs.
- Two cross-process, per-UID slots in the private runtime directory, flock and fsynced run-ID markers. A process crash or ambiguous create fences its slot for operator review rather than permitting unsafe reuse. Markers are runtime-session state, not durable reboot receipts. The slot status command reports occupied/fenced slots. No automatic arbitrary container cleanup.
- Immutable local image ID verified before create; no image pulls. Nonrecursive private read-only workspace bind, read-only image root, isolated namespaces, network none, dropped capabilities, no-new-privileges, no host proxy, bounded tmpfs. This is a local pilot, not a security claim for arbitrary images.
- 0.25 CPU, 128 MiB RAM, no swap, 16 tasks, 16 MiB /tmp, 8 MiB shared memory, maximum requested runtime 30 seconds; bounded captured stdout/stderr 32 KiB each and 1 MiB consumption ceiling per stream. Extra output beyond capture is drained only up to that ceiling, then execution is stopped. Native runtime timeout plus outer deadline.
- Create and attach by generated identity; cancellation is per handle; dropping the handle requests cancellation and the owner task retains the slot. Runtime removal and exact container absence checked before slot release. Unknown exit codes remain unknown; do not infer OOM from 137. Runtime artifacts are confined to the generated private working directory. Runtime-reported absence does not independently attest an empty kernel cgroup after a crash.
- `roxi-agent sandbox-status` reports actual controller availability, slots and headroom, with unverified I/O and persistent-storage quota explicitly false. Full-isolation admission fails closed. It is not a grant of permission to run remotely.

## Evidence

Use `bash crates/roxi-agent/tests/fixtures/sandbox/run_enforcement.sh` as the unprivileged developer with Podman and a working user systemd session. Builds a tiny static Rust scratch fixture locally, never pulls an image, bounds all workloads and cleans its own fixture image and temporary directory. The ignored runtime test must be run explicitly; the regular unit suite does not count it as a pass.

On joolio-dev, Podman 4.9.3 rootless, systemd manager, cgroup v2. Delegated controllers: cpu, memory, pids. I/O is **not** delegated. ext4 workspace on LVM; no persistent project quota verified. User bus required correcting the inherited root runtime environment for the QA commands, without changing the service or host configuration.

The real fixture observed CPU throttling, the pids.max boundary and rejected thread creation, tmpfs ENOSPC at 16 MiB, and a kernel memory.events oom_kill increment when a bounded 144 MiB child exceeded its verified 128 MiB cgroup limit. Podman previously reported exit 137 without OOMKilled, so the kernel counter (not exit-code inference) is the acceptance evidence. The test also checks actual two-container overlap, third-slot denial, independent cancellation, sibling completion, output-limit stop, timeout, runtime cleanup and unchanged workspace. The existing read-only sandbox fixture passed after the runner refactor. Final native regression: 53 passed, 0 failed; separate real rootless runtime acceptance: 1 passed, 0 failed. Final observed values: 9 CPU throttles, 16 active tasks, 5 denied thread creations, 16,777,216 bytes scratch capacity, one kernel OOM kill. Concurrent cancellation/sibling completion took 9,360 ms including container setup and cleanup; complete runtime acceptance took 24.90 seconds. Both slots were empty and no pilot containers remained.

An existing managed-authority sibling test was wall-clock-sensitive under concurrent SQLite tests: the sibling's 2-second authority expired. The regression fixture now isolates stale managed work versus an unrelated local sibling; the actual authority TTL and implementation remain unchanged. The prior managed mTLS integration tests retain separate evidence for two managed profiles.

## Remaining gates

ALPHA-08B must connect a trusted native worker and approved pinned workspace handoff to the durable execution supervisor, with verified per-worker kernel evidence, process lifecycle and crash recovery. ALPHA-08C requires actual I/O controller delegation and verified rate limits plus hard persistent project storage quotas and writable policy. Do not treat tmpfs space as a persistent disk quota. ALPHA-08D requires measured fair admission, overhead and actual stalled-worker/active-revocation acceptance. The two local sandbox slots do not yet form a single cross-installation global scheduler for the managed read pilot. No production migration, restart, root-level changes or external network exposure were performed.
