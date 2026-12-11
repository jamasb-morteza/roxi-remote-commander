# ALPHA-04E.2 — Real executable/argv: local foundation (partial)

Historical checkpoint: managed completion is recorded in [ALPHA-04E.2 managed executable acceptance](alpha-04e2-managed-executable-execution.md). This checkpoint introduces an actual, explicitly approved local developer workload through the existing rootless Podman backend. It is not a new managed MCP admission path.

## Contract and isolation

- `run-developer-local ROOT SHA256_IMAGE SECONDS ENTRYPOINT [ARGS...]`: requires interactive terminal consent to the displayed SHA-256 approval digest and exact canonical root identity (device/inode/mount ID), immutable local image ID, executable, literal argv and runtime. No remote-supplied path, no implicit approval, no image pull. The approved image and Podman configuration remain operator-trusted. No host shell interprets the argv; a compiler or build system can spawn children within the sandbox.
- Rootless Podman 4.9.3 rejected direct proc-FD mounts with permission denied. The developer mode instead stages a bounded private read-only snapshot using the pinned root FD and openat2 confinement. It rejects symlinks, hardlinks, special files, nested mounts, unsafe names, over-limit directories and changed metadata during a copy. Limits: 64 MiB total, 4096 entries, depth 32. This is not a globally atomic repository revision or a hostile same-UID isolation guarantee. The original workspace is not mounted. Large repos and symlink-based dependency trees are not yet supported.
- The existing two-slot fence, CPU 25%, RAM 128 MiB, PID 16, no network, no host proxy, read-only root filesystem, dropped capabilities, no-new-privileges and exact container cleanup remain in force. Developer mode adds a private 32 MiB executable build tmpfs to the existing 16 MiB /tmp; no artifacts are persisted back into the workspace. The first Ctrl-C requests cancellation and awaits cleanup. An ambiguous crash leaves a fenced slot; no automatic retry or restart cleanup is claimed.
- Local receipt records actual inspected container exit status, separate bounded stdout/stderr and verified removal. Existing capture limit: 32 KiB retained per stream, 1 MiB processed per stream, no new durable streaming/spool. Staging and runtime helper I/O do not have a guaranteed wall-clock deadline if the kernel stalls.

## Actual offline acceptance

On joolio-dev, a disposable scratch image was built using locally installed Git, Make, GCC, BusyBox and required shared libraries; no pull or network. A disposable git repository was created and the actual Git executable read its commit subject. Make compiled a real freestanding Linux x86_64 executable using GCC/assembler/linker, ran it, and verified a generated artifact. Output included BUILD_OK, COMPILED_OK, TEST_OK, TEST_STDERR. Exit code 0; a failing Make target returned exit code 2. A literal argument containing spaces and shell metacharacters was returned unchanged. An attempt to write to the snapshot failed with read-only filesystem; the source remained unchanged. A running Make child was cancelled with verified container removal, no occupied slots. Explicit approval denial refused admission. Unit tests cover renamed root, symlink, hardlink, oversized file and slot fencing.

The initial expanded compiler fixture lacked system include paths; the freestanding fixture now uses -nostdinc/-ffreestanding and passed. Reproduce using:

    export PATH="$HOME/.cargo/bin:$PATH"
    bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh

## Remaining gates

Managed operation and exact local per-job executable/image approval, current OAuth/execute scope, signed claim/GO, pinned workspace binding, independent Hub validation, forward SQL constraints/triggers, bounded durable two-stream capture with UTF-8 framing and real exit code, stop and replay/recovery across disconnect/restart, actual MCP-to-Runner workload acceptance, verified cleanup after owner loss, external acceptance and production review. The previous managed recipes and their exact output grammar are intentionally unchanged. General stdin/PTY, arbitrary host PID, persistent writeback, arbitrary image pulls and host shell remain disabled.

## Verification

71 distinct ordinary Runner tests passed (full suite followed by targeted CLI regression with one new test), zero failures. Both explicitly enabled real sandbox integration tests passed: developer executable workload and existing resource/lifecycle enforcement (CPU, PID, memory, output flood, deadline, sibling isolation and cancellation). Rust format and git diff --check passed. Other ignored native and managed end-to-end tests were not repeated; Hub/transport code is unchanged.
