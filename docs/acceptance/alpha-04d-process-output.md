# ALPHA-04D — Bounded durable output checkpoint

The isolated testing MCP tool `read_process_output` accepts the organization, project and process job UUID, stream (`stdout` or `stderr`), optional byte cursor (default 0), and optional page size (default 4096, allowed 4–4096). Follow `next_cursor` on the same job and stream. Pages end on UTF-8 boundaries. EOF describes the stored stream, and `truncated` describes the source receipt, not the current page. Pending jobs have no output; cancelled and unknown jobs have no readable receipt. There is no live output before a verified terminal receipt.

The tool requires a current `process.request` credential and existing job-owner, organization, project and workspace authorization. It reads state and receipt from the same authorized snapshot, rejects non-process jobs and denies subsequent reads after a grant change. The generic MCP result path checks the process credential as well, so it cannot bypass this boundary. The original process request counts once; fetching its existing result pages does not create intent or dispatch work.

The real isolated OAuth/mTLS/native fixture reconstructs the fixed output from multiple pages and rejects an out-of-range cursor. The process MCP contract test covers discovery, no output before a receipt, actor/scope denial, grant downgrade, and generic-result bypass denial.

The subsequent live-output implementation and acceptance are documented in [alpha-04d1-live-process-output.md](alpha-04d1-live-process-output.md). Reviewed lifecycle/interaction semantics and general process support remain open. No arbitrary command input, host PID access, unrestricted terminal or production enablement.
