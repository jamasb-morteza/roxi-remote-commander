# ALPHA-05D.1 — Bounded directory operations

Scope: isolated development pilot. ALPHA-05D remains open for cross-parent move and subtree policy. Do not activate production by setting a flag.

## MCP contracts

Use existing project-first routing with organization_id, project, machine, optional workspace, request_id and path. Each accepted logical request is one quota unit; exact request retries reuse the existing intent. The caller must poll get_job_status/get_job_result and the local owner must separately approve execution. Polling, receipts and retries do not consume additional quota.

- list_directory: jobs.submit, read lane, "." selects the workspace root, otherwise a strict workspace-relative directory path. Returns JSON with path, entries[{name,kind}], truncated. Only regular single-link files and directories, no contents or absolute paths. At most 96 entries and at most 1024 examined directory entries (plus the bounded end-of-list probe). Sorted returned subset, not a consistent snapshot or pagination contract. truncated means some entries were omitted, inaccessible, invalid or exceed the bound. Link/special file/non-UTF-8/control-character/staging names and cross-mount entries are not returned. No recursive traversal.
- create_directory: files.write, mutation lane, one missing child under an existing approved parent, mode 0700 subject to local filesystem policy. No recursive parents, no replace. Typed success receipt {kind:"created",path}.
- move: files.write, mutation lane, destination is another strict relative path in the same parent. Only owned, non-shared-writable regular single-link files and empty directories are admitted. Uses renameat2(RENAME_NOREPLACE). No replacement or exchange; preserves source inode rather than copy/delete. Typed success receipt {kind:"moved",path,destination,entry_kind}. No arbitrary recursive move, deletion, cross-parent, cross-workspace, or cross-filesystem move.

The existing read/submit and write-account scopes, explicit project/workspace grants and testing-only mutation environment checks remain mandatory. New directory intents are testing-only; the ordinary application's routes do not expose the new pilot tools. PostgreSQL's mutation_lane_only constraint now includes create_directory and move, rejecting old read-lane claims independently of Rust dispatch. The existing file receipt JSON is unchanged. The Hub validates directory receipt type, exact full relative paths, bounded listing size, entry types, sorted uniqueness and safe names.

## Native isolation and failure semantics

All operations reuse the existing scheduler, local consent, pinned root, durable journal, one-use authorization, resource checks and mTLS identity. For listing, openat2 rejects symlink/magic-link traversal, cross-mount lookup and escapes; directory enumeration uses the already pinned directory FD. The listing policy permits getdents64 without mutation rights. For creation and move, the existing owner-controlled parent path and supported local filesystem rules are retained. The worker receives only one parent FD and the existing Store lock. Create policy permits mkdirat and the corresponding Landlock make-directory permission, but no remove/rename. Move policy permits renameat2 only with RENAME_NOREPLACE and the matching Landlock create/remove rights, without REFER, mkdirat or unlinkat. Revalidate source inode and entry type after the commit gate. Directory fsync is required for success; creation also syncs the new directory. No blind cleanup or retry after an uncertain side effect. A successful syscall followed by loss of the result before durable receipt creation remains unknown; never automatically rerun. Reconcile only exact existing durable receipts where permitted, without inventing success for an unknown outcome.

The writer lock and inode rechecks are cooperative protection, not an absolute guarantee against a hostile same-UID process racing between identity check and rename. Directory listing is not a snapshot of a changing directory. No filesystem quota is added. No broadening to network filesystems. No live production migration or service restart.

## Evidence

- Native listing test covers bounded output, root/subdirectory paths, omitted links, hardlinks, stage names and traversal.
- Real delegated systemd/landlock/seccomp workers list, create, rename empty directories and regular files, deny destination collisions, nonempty directories, links, traversal and cross-parent input, cancel before commit, and replay the durable receipt.
- Native authorization-hook fault test races destination creation and source replacement against the actual worker. Neither replaces the competing destination or moves the replacement source. Actual mkdir followed by discarded worker response remains unknown after journal reopening; replay is rejected.
- Real OAuth PKCE token through the MCP router, local read pilot and managed mutation owner on loopback HTTPS/mTLS/PostgreSQL. The same token submits list_directory, create_directory and move. Tests confirm wrong profile and wrong root rejection, exact request replay, read-lane refusal and independent SQL lane constraint, typed receipts, cancellation, unchanged other workspace and one quota unit per logical request. The fixture uses default stack and real native workers.
- Remaining ALPHA-05D.2: explicitly pin two parent directories and authorize both through a dedicated confinement policy before permitting same-workspace cross-parent moves; define safe nonempty-directory/subtree policy, bounded validation and race/recovery acceptance. Do not use a broad common-ancestor writable grant. Unrestricted deletion and bulk transfer remain deferred.

## Final verification

59 ordinary Runner tests, eight explicitly invoked native worker and fault tests, two opt-in managed OAuth acceptance runs, and 49 Hub integration/regression tests passed: 118 successful test executions across configurations, zero failures in the final run. All ran with default stack. Four additional repeated OAuth tests with ROXI_QA_MCP_SDK_DIR enabled passed (122 executions total including repeats), including independent MCP SDK 1.32.2 real HTTPS discovery, initialization, scoped tool lists, pending read/replay/polling/cancel and local PKCE/refresh/revocation. The ordinary full submitter read pilot exposes nine tools and the mutation-authorized local OAuth pilot thirteen; restricted read-only scope remains five. The independent SDK tests are loopback read-pilot compatibility tests, not live ChatGPT or off-host directory execution.

Earlier fixture failures from group-writable permissions under umask 0002 and a disconnected target session were corrected in fixture setup; no security policy was relaxed. Both Rust formatting checks, git diff --check and SDK JavaScript syntax check passed. Existing rustls ring deprecation warnings remain. Independent rootless sandbox acceptance, power-loss, hostile same-UID race protection and production rollout are not claimed. No live migration, service restart, laptop modification or new worktree.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-directory-final.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_read_worker --test native_mutation_worker -- --ignored --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --skip mutation_crash_helper --test-threads=1
    export ROXI_QA_MANAGED_MUTATION=1 ROXI_QA_LOCAL_OAUTH_MUTATION=1 ROXI_QA_DIRECTORY_ONLY=1
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_DIRECTORY_ONLY
    export ROXI_QA_LATE_CANCEL_ONLY=1
    bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_LATE_CANCEL_ONLY ROXI_QA_LOCAL_OAUTH_MUTATION
    bash scripts/test.sh --features local-mcp-oauth --test device_connections --test device_protocol --test project_workspaces --test mcp_mutation_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test native_workers --test mcp_http_feasibility --test mcp_oauth --test mcp_diagnostics --test identity_organizations -- --test-threads=1 --nocapture

Optional SDK-enabled regression using the installed independent SDK (adjust path to the pinned SDK installation):

    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test local_mcp_oauth --test mcp_oauth -- --test-threads=1 --nocapture
