# ALPHA-05D.2 — Same-workspace cross-parent move

Development-only acceptance extends the existing typed MCP move contract. No production service activation, database migration or new external scope is needed. The scope is files.write, an explicit write grant on the resolved workspace, one logical request quota unit, signed local consent and the existing managed mutation commit boundary.

## Contract and limits

Both paths must be strict workspace-relative paths; both parent directories must already exist and be owner-controlled. The source and destination may have the same leaf name in different parents. Reject identical paths, destination inside source, symlinks, traversal, mount crossings, untrusted parent ownership or shared writable ancestors. Do not copy/delete, overwrite, exchange, move across workspaces or filesystems, or follow links. The original source inode is moved by renameat2 with RENAME_NOREPLACE. The existing typed receipt retains both full relative paths.

A regular single-link file or a complete safe directory subtree is admissible. Subtree validation includes the root node, at most 256 nodes and depth 16 (root depth zero), with bounded relative paths. Each node must have safe UTF-8 naming, owner UID, no group/world writable or special mode bits, no staging names, no symlink, hard-linked file, mount crossing, special file or invalid metadata. Exceeding any bound rejects the entire move. The native worker scans metadata, not content. Directory enumeration and memory usage are bounded; no unbounded recursion or partial success. Listing retains its separate 96-entry nonrecursive contract. Large subtrees, bulk transfer and unrestricted deletion remain outside the pilot.

## Isolation and recovery

- Resolve source and destination independently using openat2 with BENEATH, NO_XDEV, NO_SYMLINKS and NO_MAGICLINKS. Keep both parent FDs pinned. Revalidate their inode/device/mount identities before and after the durable commit handshake and again before accepting a success receipt. Bind the destination identity to the local operation digest. Same-parent operations keep the two-descriptor private channel; cross-parent operations require exactly three descriptors (source, owner lock, destination).
- The trusted, fixed Linux x86_64 native worker uses Landlock ABI >=4, cgroup v2 and seccomp. Landlock grants only the two actual parent trees, not a separately widened common-ancestor rule. Source has read, remove, make and REFER; destination has read, make and REFER, so moving a subtree cannot gain Landlock rights. Same-parent rename needs no REFER. The fixed syscall filter pins renameat2 to the ordered source/destination dirfd numbers and RENAME_NOREPLACE, protects those descriptor slots against close/reuse, and does not permit fcntl, rename exchange, mkdir, unlink, write-open or network/process creation in this move policy (Landlock denies write-open). Runtime negative probes attest the forbidden fd pairs and flags before GO. A parent which is itself the workspace root necessarily has inherited Landlock rights over its descendants: the exact-fd filter and validated leaf-only typed implementation are essential, not a claim that Landlock filters path strings.
- Take nonblocking cooperative exclusive locks on both parent open descriptions. Bound a metadata snapshot of every node (birth/inode/mount identity, ownership, type, link count, mode, size and timestamps); rescan immediately after commit authorization. A changed source rejects the move. Destination exclusion is atomic in the kernel. Post-rename rescan must match the source snapshot, allowing the moved root's expected ctime change; sync both parent directories for successful metadata durability. This does not independently fsync pre-existing file contents.
- Existing cancellation boundary, actor/device authorization, scheduler workspace overlap exclusion and durable mutation journal remain authoritative. After irreversible GO, loss of a conclusive receipt is unknown and cannot be automatically rerun. Actual mutation followed by a lost result is not claimed to be a failed mutation. No cleanup or rollback of a moved subtree is attempted.

This is protection for a cooperative owner-controlled workspace with a trusted fixed worker, not a transactional filesystem snapshot or immunity to a hostile same-UID process racing in the interval between a check and rename. File metadata validation is not content hashing or an anti-malware scan. Parent identity checks and postcondition scans detect tested changes, not every possible concurrent change-and-revert. Off-host production deployment, power-loss durability, actual cross-mount fixture and unrestricted/large subtree handling are not claimed. Existing openat2 NO_XDEV and equal mount/device checks fail closed.

## Acceptance

- Native cross-parent file and nonempty subtree relocation, same-leaf and ancestor/descendant parent cases; no-overwrite, bounds, unsafe child, traversal, cancellation and parent symlink rejection. Existing same-parent and file mutation behavior retained.
- Real native fault injection: replace either parent during authorization, change a descendant, race destination creation; reject without moving the source. Lose response after actual cross-parent move; journal reopening reports unknown and rejects replay. Descriptor-channel shape and kernel argument-filter probes reject wrong descriptor count/direction and overwrite flags.
- Actual local OAuth PKCE token -> MCP -> PostgreSQL -> loopback mTLS managed native worker. Move a nonempty directory across parents, then move its file back into the other parent. Check exact typed receipts, quota, replay, durable events, read-lane fence, invalid destination and separate workspace contents. This is actual native execution, not a live ChatGPT/off-host linking test.

## Final verification

60 ordinary Runner tests, nine explicitly invoked native worker and fault tests, one dedicated managed OAuth cross-parent acceptance run and 49 Hub integration/regression tests passed: 119 successful test executions, zero failures in the final run. All ran with default stack. Hub regression included independent MCP SDK 1.32.2 HTTPS discovery, initialization, scoped tool lists, pending read/replay/poll/cancel, local PKCE/refresh/revocation. The native cross-parent acceptance was exercised separately through actual local OAuth and mTLS with a real worker. Existing mixed-lane and Write/Edit/Read recovery regressions passed. Existing rustls ring deprecation warnings remain. No production service restart, migration, laptop modification or new worktree.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-cross-parent-final.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_read_worker --test native_mutation_worker -- --ignored --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --skip mutation_crash_helper --test-threads=1
    export ROXI_QA_MANAGED_MUTATION=1 ROXI_QA_LOCAL_OAUTH_MUTATION=1 ROXI_QA_DIRECTORY_ONLY=1
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_DIRECTORY_ONLY ROXI_QA_LOCAL_OAUTH_MUTATION
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test device_connections --test device_protocol --test project_workspaces --test mcp_mutation_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test native_workers --test mcp_http_feasibility --test mcp_oauth --test mcp_diagnostics --test identity_organizations -- --test-threads=1 --nocapture
