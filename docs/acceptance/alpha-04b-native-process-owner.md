# ALPHA-04B — Confined native process owner

Scope: local, explicitly approved fixed-recipe execution only, on Linux x86_64. This is not arbitrary command execution, a remote shell, PTY service, or managed process transport. The Hub's ALPHA-04A pending-only SQL fence and production-disabled MCP registration remain unchanged.

## Contract and owner

The native ProcessRequest matches the Hub StartProcess encoding, with the single reviewed workspace_probe_v1 recipe, a strict workspace-relative working directory (or "."), requested runtime 100–8000 ms and combined output budget 1–32768 bytes. No arbitrary binary, arguments, script, environment, input stream, host PID, or shell. The recipe runs a genuine separate native roxi-agent subprocess, establishes its working directory and returns only the fixed ASCII result "workspace_probe_v1: ready\n". No project contents, command evaluation or host inventory.

LocalProcessOwner owns an exclusive Store and one local execution slot. The operator selects an existing local profile and scope, and supplies the canonical workspace root independently. A pinned workspace and cwd are opened using openat2 with no symlink, magic-link, traversal or cross-mount cwd resolution. An approval callback receives the exact request, scoped UUIDs, actor, root/cwd identity and mount ID, trusted executable identity and digest. Denial or replacement of the root/cwd during approval prevents execution. Local identities are operator-supplied labels, not authenticated Hub grants. The pending Hub request cannot be executed automatically by this API.

The accepted job and approval digest are stored in a separate profile-bound SQLite process-journal.sqlite using existing FULL synchronous transactions and audit. The complete consent body is not stored separately. Running is recorded before launching the worker. Exact or conflicting job-ID reuse is rejected; no automatic execution replay. Startup recovery turns accepted/running jobs into unknown without a fabricated receipt. The owner retains the Store, slot and journal inside the blocking execution task until it is finished, even if a waiting future is dropped. The child retains the Store lock until kernel exit. Unexpected loss at the release boundary or uncertain cleanup is unknown. Cancellation/deadline receipts are issued only after reaping and verifying an empty cgroup. The fixed recipe has no filesystem side effects; cancellation is not a generic promise to roll back operations.

## Isolation and budgets

The locally trusted roxi-agent executable must be owned by root or the current unprivileged user, in trusted non-shared-writable ancestors, executable and not setuid/setgid or group/world writable. Before launching and before GO, compare device/inode/size/ctime/mode and the live /proc child executable identity. This is local trusted-owner metadata verification, not a signed-binary supply-chain guarantee or hostile-same-UID defense. The child receives only the pinned cwd descriptor and Store lock through a private socket, sets the cwd before confinement, closes unrelated inherited descriptors, clears ambient environment at launch and disables core dumps. Parent independently verifies actual /proc cwd identity. The worker installs parent-death SIGKILL and refuses an unexpected parent.

The process scope uses cgroup v2 CPUQuota=25%, MemoryMax=128 MiB, MemorySwapMax=0, TasksMax=16, RuntimeMaxSec=10s, KillMode=control-group. Parent verifies real cgroup membership and limits, NoNewPrivs, seccomp and reported Landlock ABI >=4 before releasing GO. Probe-specific Landlock has no filesystem access rules; seccomp denies all file opens, directory enumeration, exec, process creation and sockets after startup. Fixed negative probes verify file open, network and process creation denial. The only output is a bounded typed receipt over the private connected socket. No caller-supplied environment, network, child processes, writable mounts or arbitrary stdin. The native read/mutation policies retain their existing rights, not the new process policy.

Requested runtime starts at GO, capped by the independent 10s launch/verification deadline and configured unit lifetime. Parent enforces a combined output budget, exact recipe result and bounded error messages. Termination and cleanup can exceed the requested work time when the kernel cannot immediately stop a task; do not free a live execution slot. Disk/RAM reserve checks are capacity safeguards, not product request quota. This is one operator-owned local Store, not shared managed multi-profile scheduling. Independent stores and live hostile processes sharing the same UID are outside this pilot's guarantees.

## Local operator CLI

Use a trusted installed build in a private/root-owned non-shared-writable location, a disposable development Store and workspace, and locally selected UUIDs. The command refuses noninteractive execution before opening the Store; it prints the exact consent envelope and requires YES. Ctrl-C during execution requests cancellation. Before consent, Ctrl-C retains ordinary process termination behavior. Inspect a scoped receipt without needing to start the backend; unknown is distinct from a missing job.

    roxi-agent run-process-local DIR PROFILE JOB PROJECT WORKSPACE ACTOR ROOT CWD RUNTIME_MS OUTPUT_BYTES
    roxi-agent process-receipt-local DIR PROFILE JOB PROJECT WORKSPACE ACTOR

Never pass a production profile for QA. The run command uses only the fixed workspace probe, not command strings.

## Acceptance and outstanding gates

Real delegated user-systemd fixtures exercise the fixed native subprocess with verified isolation, exact output truncation, local consent denial, cwd replacement rejection, scoped receipt and replay, cancellation and deadline while a verified child is stopped, empty cgroup, lost worker at release, and actual owner SIGKILL with a live worker before GO. Restart recovers unknown and refuses replay. Native regression includes existing read and mutation crash/isolation tests. Hub contract encoding and pending-only fence regression remain mandatory.

ALPHA-04C must separately implement first-party process scope/consent, authenticated project/workspace/profile binding, managed process protocol, shared scheduler, bounded durable transport and reconciliation. Do not remove the SQL dispatch fence until the managed acceptance is ready. ALPHA-04D owns incremental output, permitted interaction/termination and process listing semantics. Arbitrary shell/host PID control, unreviewed external executables, streaming, actual external client acceptance and production enablement remain out of scope. No production service, database, laptop or worktree change.

## Final verification

100 successful test executions, zero failures in the final run: 62 ordinary Runner tests, four dedicated actual native process tests, three native read fault tests, six native mutation fault tests, three native read/mutation integration tests and 22 Hub regression/contract tests. Default stack, cargo build, both Rust formatting checks and git diff --check passed. A first lost-worker-at-release test exposed retention of the child's socket peer in the parent Command object, incorrectly classifying EOF as deadline. Dropping the Command immediately after spawn resolved this; the same fault test now records unknown and rejects replay. The existing read/mutation launchers were not changed by that fix; reviewing equivalent descriptor ownership there is a follow-up hardening item. The CLI noninteractive refusal was tested; interactive human approval was exercised through the local owner callback fixture rather than a real human-operated terminal. The independent rootless sandbox acceptance test and full external SDK/managed process tests were not run in this milestone.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-process-qa.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::read_worker::tests -- --ignored --skip native_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --skip mutation_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_read_worker --test native_mutation_worker -- --ignored --test-threads=1
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test mcp_mutation_admission --test project_workspaces --test device_protocol --test mcp_diagnostics --test local_mcp_oauth_disabled -- --test-threads=1
