# RC-01: Desktop Commander compatibility specification

## Evidence
2,000 call records from two authorized devices were inspected in memory. See history-summary.json for aggregate counts. Terminal start/output accounts for 1,944 calls (97.2%). Third device history was not parseable. No raw request, output, or credential is retained. The public upstream schemas and remote-device documentation were inspected; the private cloud backend was not.

Sources: https://github.com/wonderwhy-er/DesktopCommanderMCP/blob/main/src/tools/schemas.ts and https://github.com/wonderwhy-er/DesktopCommanderMCP/blob/main/src/remote-device/README.md . Upstream uses browser-authorized device enrollment and MQTT certificates. Roxi owns its own device protocol and credentials.

## Tool inventory (33 observed connector capabilities)
| Domain | Tools | Priority |
|---|---|---|
| devices/identity | list_devices, who_am_i, shutdown | P0 |
| jobs | get_tool_result, list_remote_tool_calls | P0 |
| terminal | start_process, read_process_output, interact_with_process, force_terminate, list_sessions, list_processes, kill_process | P0 |
| filesystem | read_file, read_multiple_files, write_file, create_directory, list_directory, move_file, get_file_info, edit_block | P0 |
| permissions | get_config, set_config_value, review_device_call | P0 |
| audit | get_usage_stats, get_recent_tool_calls | P0 |
| search | start_search, get_more_search_results, stop_search, list_searches | P1 |
| documents | write_pdf | P2 |
| support | search_remote_support, read_remote_support_article, report_remote_support_outcome | P3 / own service only |

## Proposed compatibility contracts
Keep familiar names where safe; identity comes from validated authentication, not caller-provided identity. Require authorized device selection. All mutations require policy and local enforcement. MCP adapter maps validated input to a domain DTO and invokes a reusable action.

- start_process: command, timeout_ms, optional shell and verbose_timing. Return job_id, process_handle, optional positive PID, state, exit_code, output preview and cursor. Wait timeout is not cancellation. Explicit authorization and confinement are mandatory.
- read_process_output: process_handle, optional legacy pid, offset, length, timeout_ms. Offset zero = unread in caller stream, positive = absolute, negative = tail. Provide immutable cursor for reliable replay and multiple clients. Return state, lines, next cursor, truncation marker, exit code if terminal.
- read_file: path, offset, length; support text first. URL reads and rich document parsing deferred until separate threat model. Constrain paths, reject traversal and unsafe symlinks.
- write_file: path, content, mode rewrite/append; atomic writes, revision checks and size limit. edit_block requires expected replacement count; reject stale revision, ambiguous matches and conflicting edits.
- get_tool_result: job_id; return pending/running/terminal/unknown, structured error and bounded output. Never reexecute blindly after a disconnect.
- get_config, list_sessions: authenticated scope only; redact secrets; do not expose credentials or unrestricted process metadata.
- Remaining tools require explicit DTO schemas and positive/negative contract tests before implementation. Stop/cancel and disconnect/revoke are distinct operations.

## Acceptance gates
Test MCP version negotiation, tool discovery, schema validation, structured output, transport failure, idempotency, job reconciliation, cursor pagination, tenant/device boundaries, deny-by-default policy, approval binding, and redacted audit. Use synthetic fixtures patterned on observed fields, not private transcripts. Never run arbitrary historical commands as tests. Actual MCP integration and target-client tests belong to RC-02/RC-10. See ADR-0001 for package selection.

## RC-01A: initial typed compatibility contract (verified 2026-12-07)

Implemented Rust DTOs for the four high-frequency request shapes and test-only empty-argument fixtures for get_config/list_sessions. The seven synthetic fixtures cover all six tools seen in the sampled history (2,000 calls). Three Rust tests validate fixture parsing, ten invalid/out-of-scope shapes, and the 3-second caller wait bound. Initial contract rejects URL reads and rich-document arguments; caps line count at 1,000, command size at 64 KiB and write payload at 1 MiB. These are conservative proposed limits, not yet production policy. Shape validation is not authorization or path confinement. No remote execution tools are registered. Remaining tools and response schemas are still open under RC-01.

## RC-01B: Full draft tool contract inventory (verified 2026-12-07)

`tool-contracts.v1.json` contains proposed Roxi request/response JSON Schemas for all 33 observed tool names, required scopes, mutation flags, priorities, and synthetic positive and negative examples. 29 are planned, PDF editing is deferred (1), and the upstream vendor's three support tools are vendor-only with an unsupported result. These are Roxi contracts, not claimed byte-for-byte copies of upstream responses. Transport-only deviceId is resolved and removed by the future authenticated adapter; link_id is not accepted. Legacy PID and call_id selectors are supported at the contract level, with explicit ambiguity rejection. URL reads, structured document edits, and unbounded search are intentionally excluded from the initial scope. Policy, device authorization and actual side effects remain future implementation gates.

Shared Rust DTOs include distinct UUID identities, opaque bounded output cursors, structured errors with retry dispositions, job state/results, and paged output. Unknown outcomes require reconciliation rather than blind retry. Successful jobs cannot carry an error or nonzero exit code. Nonterminal jobs cannot carry exit codes. Output sequence must increase strictly, and further pages require a continuation cursor. The JSON Schema character limits are shape limits; runtime actions must also enforce byte, resource, path and authorization limits. JSON Schema validation is development-only (Python jsonschema); production workers and protocol implementation remain Rust.

Verification: `python3 tests/compatibility/validate_tool_contracts.py` passed 254 checks (33 requests, 33 responses, 33 error responses and 155 negative checks). `cargo test --locked --features mcp-for-laravel-rust --test desktop_commander_contracts --test protocol_contracts --test mcp_diagnostics -j 2` passed 9 tests. `cargo fmt --all -- --check` passed. No remote execution tools or HTTP MCP routes enabled. Full runtime implementation and upstream wire-equivalence testing are outside this draft-contract milestone.
