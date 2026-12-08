# ALPHA-06A — Scoped fair admission and cooperative workspace leases

2026-12-09, joolio-dev development tests. ALPHA-03B remains blocked on the authenticated CaddyUI change; this work has no external network dependency.

## Decisions

- The diagnostic Scheduler::new API remains available for trusted fixtures. Scheduler::new_scoped requires explicit locally registered (profile, project, workspace) bindings and caller-configured queue limits. Never register a root solely from remote input.
- Round robin chooses a profile then an eligible project; adding projects no longer multiplies profile turns. Queue caps aggregate across profiles for a project, across projects for a profile, and across projects for each profile-local actor. Host and running limits still apply. This is equal-turn fairness, not CPU-time fairness or a guarantee against a deliberately oversized local quota.
- Registered directories are pinned using Workspace::open, with canonical path, device/inode ancestry and mount identity checked before admission. Nested, identical and canonical alias roots share exclusive cooperative leases regardless of UUID. Subtree mount roots are rejected conservatively. Registration count is capped at 256; queued/running bindings cannot be silently changed.
- Missing/stale bindings fail closed; if an active root changes, new scoped admission stops until the active slot is released. Revalidation is bounded to unique workspace keys per scheduling turn.
- Scheduler is memory-only and trusts its local caller to verify authorization and terminal worker state. No production job dispatch, arbitrary command execution, network exposure or automatic worktree creation. No migration.
- This is cooperative conflict coordination in one scheduler, not an OS sandbox or protection against concurrent external mount/rename activity, arbitrary shell writes, separate processes/supervisors or unreviewed shared caches. Scope-bound durable registry, revocation/cancellation, restart fencing, real worker lifecycle, OS enforcement, I/O/quota and actual multi-account workloads remain ALPHA-06B/08/10 work.

## Evidence

Command:
```sh
cargo test --manifest-path crates/roxi-agent/Cargo.toml --locked --test scoped_admission --test local_core --test shared_host_concurrency --test workspace_read --test job_receipts -j 2
```

25 passed, 0 failed: 7 scoped admission, 9 local core, 1 concurrency fixture, 4 workspace operations, 4 job receipt tests. New tests cover profile-first fairness, aggregate profile/actor/project queue limits, nested/alias roots, independent progress, cross-scope denial, replaced root, active-root uncertainty and explicit local registration. No uncontrolled workload or changes to live services. Raw test log on dev host: /tmp/roxi-alpha06a-final.log.
