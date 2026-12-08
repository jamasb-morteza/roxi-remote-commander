# Development build cache maintenance

The shared Cargo build directory is a generated cache, not a deployment directory. Current binaries in project target/debug paths, PostgreSQL, profile stores, source, node_modules and Cargo registry are preserved. No production service or user data is cleaned. Native backend runtime remains Rust; the Python maintenance script is a development-only operator utility.

## Policy
- Disable incremental compilation for the root project's dev profile (the test profile inherits dev); the standalone Agent already disables it in dev and test.
- Prefer focused tests during implementation and run the complete suite at acceptance. Avoid rebuilding the entire dependency graph after every step.
- Inspect after a full regression and when disk usage exceeds 85%, and at least weekly during active development. Run the following dry run before explicit cleanup. This is a manual maintenance policy, not an installed recurring destructive task.

```bash
cd /opt/roxi-remote-commander
python3 deploy/scripts/prune-build-cache.py
# Explicit opt-in to include all shared disposable incremental artifacts:
python3 deploy/scripts/prune-build-cache.py --shared-incremental
# Apply the reviewed scope only when no build is active:
python3 deploy/scripts/prune-build-cache.py --shared-incremental --apply
```

The script is specific to the current Cargo build-dir layout on joolio-dev. It refuses root, takes both existing Cargo build locks nonblocking, checks for active compiler/build processes, uses canonical owner-checked directories, and selects only recognized executable-producing Roxi hashed cache units whose contents have no symlinks, external hardlinks, or visible running executables. Shared incremental pruning is explicitly opt-in because it also affects other projects' next compilation. It does not remove other packages' artifacts or dependency/registry caches. This is maintenance under a cooperative local development user, not a security sandbox. Run only on an idle build host; a compiler using unrelated build paths or an unreadable process cannot be fully audited. Deleted test executables will be rebuilt when next needed. Do not remove arbitrary QA directories or database backups without confirming their ownership and lifecycle.

## 2026-12-08 cleanup evidence
Before: 90% usage, 10,519,859,200 available bytes. Dry-run and apply selected 111 unused generated cache units (~5.19 GiB). After: 84% usage, 16,096,870,400 available bytes (5,577,011,200 bytes recovered). Shared build cache 9.4 GiB -> 4.5 GiB, native Agent target 968 MiB -> 704 MiB, registry unchanged at 641 MiB. Current backend/Agent/Joolio Infra executable inode identities preserved. All five Roxi user services active, /up HTTP 200. No active build at cleanup, no service restart, no database or unrelated project source deletion. Some old unlinked running executable inodes and inaccessible root-owned storage remain; no privileged inspection or cleanup attempted. RC-04C.2e remains pending; this is maintenance only.
