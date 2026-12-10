# ADR-0006: Request quota and independent host capacity
Status: Accepted product principle (2026-12-10); accounting details below are proposed implementation defaults and must be validated before release.

## Decision
Product quota is the number of logical requests, not CPU time, memory, disk space, I/O bandwidth, IOPS or execution duration. No conversion of hardware usage into request units. Resource telemetry enables operators to understand how many Roxi clients and concurrent operations a machine can sustainably support. A connected idle client and a running job are not equivalent capacity units.

This supersedes conflicting quota and mandatory filesystem-quota/I/O-throttling requirements in ADR-0005 and historical acceptance reports. Do not remove existing path confinement, authorization, cancellation, process reaping, timeout or crash fencing. Existing pilot cgroup safety controls and host emergency reserves remain separate safeguards; future hard hardware ceilings are explicitly operator policy, not commercial quota.

## Request accounting (proposed implementation)
Count one authorized logical user/client tool invocation admitted at the central control plane, using a stable scoped idempotency key and atomic durable PostgreSQL accounting. A retransmission of the same logical invocation must not count twice; a different user invocation is a new request. Control-plane heartbeats, reconnects, internal retries and telemetry should not consume product quota. Proposed policy: accepted requests count even if subsequent execution fails; unauthorized and quota-denied requests do not count. Exact scope hierarchy, allowance amounts, reset windows and operation classification are configurable design decisions to finalize, not fixed customer entitlements. Avoid a check-then-increment race. Preserve tenant isolation, durable usage and explicit reset semantics. Do not expose credentials or raw sensitive request bodies in accounting.

## Capacity and monitoring
Show host total/used/free CPU, RAM and disk, swap, pressure, I/O throughput/latency where available, active/idle clients, profiles, workers, queued and running requests. Attribute consumption per host/profile/project/worker/job when measurable and show unsupported/stale values as unknown. Report CPU as a clearly defined percentage and avoid double-counting descendant resources and shared storage. Estimate safe concurrency from representative workloads, workload mix, peak resource usage, latency and reserve headroom; expose assumptions and uncertainty. Do not promise a fixed maximum number of connected clients from hardware alone.

Quota used/remaining/reset, rate limiting, concurrent capacity, authorization and local execution safety are different states and errors. A quota-exhausted account must not block unrelated accounts. A temporarily busy host must not consume quota merely because a job was queued or denied by capacity policy; define the exact atomic acceptance boundary accordingly. Optional hardware protections can stop unsafe work without changing the quota formula.

## Acceptance
Separate request-accounting tests (concurrency, replay, reset, authorization, tenant scope and durable recovery) from capacity benchmarks and telemetry tests. No mandatory cgroup I/O delegation or hard filesystem project quotas for product quota. Operation-specific security and lifecycle acceptance still required before remote writes or terminal exposure. No production service activation or host configuration changes in this decision.
