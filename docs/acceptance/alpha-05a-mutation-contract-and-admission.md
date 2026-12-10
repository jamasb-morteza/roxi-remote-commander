# ALPHA-05A — Revision-guarded file mutation contract and admission

Status: scoped implementation and acceptance complete (2026-12-10, joolio-dev). This is a working local mutation implementation and authenticated MCP pending-intent vertical slice, NOT a completed remote write worker or production file mutation service.

## Contract

- write_file: path, expected_revision (null/omitted means create-only; lowercase SHA-256 means replace-only), content (UTF-8).
- edit_file: path, expected_revision (mandatory SHA-256), old_text (exactly one nonempty literal occurrence), new_text. Missing or multiple/overlapping matches conflict. No unguarded overwrite.
- Both use the same project/machine/workspace selector and logical request UUID as read/search. The encoded operation is capped at 16 KiB for this first pilot. Larger files and chunk/patch transfers need a separate contract. The local existing file size cap is 1 MiB.
- Native Mutation serializes the same shape as Hub Operation. Independent read-only Runner DTO rejects the new kinds. Existing read/search digests are unchanged.

## Authorization and admission

A new explicit requested workspace capability write allows read and pending mutation, never terminal execution. Read and execute do not imply write. Only owner/developer memberships with verified accounts may receive the write grant; setting it is testing-only. Role/membership changes revoke grants under the existing lifecycle. Ordinary web grant inputs/UI are unchanged. Mutation requires an explicit routed development/testing machine (not production/staging/unknown) and fresh locked write grant. It cannot be submitted through the legacy direct binding action.

The separate test-only MCP registration exposes write_file and edit_file at /api/mcp/filesystem-mutations; existing read endpoint stays restricted to its original tools. Existing short-lived test credentials default can_mutate=false. A trusted test fixture must explicitly issue a mutation credential for the files.write scope, in addition to the database write grant; current expiry/revocation is checked within admission. No real OAuth tokens gain this ability and no production registration/activation. Package authentication hides unknown/no-scope endpoints with 404 in this non-OAuth test mode.

Reuse the existing remote_job_intents ledger and request-count quota. A valid accepted intent consumes one unit, exact replay returns its original ID/target, changed operation with the same request ID conflicts, rejected requests and retries do not charge. Cancel does not refund. No file contents returned in intent/status response. Operation payload is stored as ordinary JSONB in the isolated ledger: production content redaction, retention, access and secret-handling review remain mandatory.

Three independent fences prevent accidental read-path execution: legacy/managed read lease lookup filters read_file/search_files, ReadOffer explicitly rejects mutations and the native read DTO cannot decode them. New DB CHECK restricts mutation kinds to pending_approval/cancelled, including direct claim updates. No worker can claim mutation through this version. Remove or replace this database fence only in a future reviewed migration after a distinct mutation lane is implemented and tested.

## Local native executor

Reuse the existing pinned-root openat2 atomic replacement implementation. The typed local mutation API and new operator-only CLI accept JSON via stdin (no file contents in arguments or success receipt):
    roxi-agent mutate-file-local ROOT < operation.json

Existing edit-file-local remains unchanged in scope. Exact literal edit reads the expected revision, calculates the replacement, then uses the existing locked revision recheck and atomic rename. Creation is RENAME_NOREPLACE; replacement requires current revision, safe parent and regular single-link file with accepted metadata. Preserve mode/group on replacement; new file mode 0600. Temp file is synced before rename; cleanup is disarmed after rename. Directory fsync failure after rename reports MutationOutcomeUnknown (re-read rather than blind retry). Local executor is cooperative CAS, not an isolated remote writer or a guarantee against a hostile same-UID/external writer racing rename. No cancellation-after-commit guarantee. Directory listing/create/move, dedicated writable sandbox, process crash/reaping, durable mutation receipts and reconciliation are future steps.

## Tests

- Native workspace tests exercise actual creation/replacement and UTF-8 literal edit, stale revision, missing/multiple/overlapping matches, size bounds, symlink/hardlink/path escape and cooperative concurrent replace. New CLI test spawns the built binary, writes/edits a real private temporary file, verifies exact contents, rejects stale and oversized operations, and verifies no content echo or leftover staging file.
- Hub tests use the guarded isolated PostgreSQL database and actual Laravel MCP router. Verify read/execute grants cannot mutate, owner alone is insufficient, cross-organization denied, exact dedicated scope, old credentials and revoked token denied, invalid path/revision/payload/empty match denied, exact wire parity and read DTO rejection, accepted/replayed/cancelled intent and quota, read lease offer/claim denied and database direct claim rejected. Ordinary read offer remains available, and existing managed read execution passed regression. No physical remote mutation attempted.

## Final verification

Guarded PostgreSQL regression: 48 passed, 0 failed (10 Device Connections, 6 Device Protocol, 8 Identity/Organization, 3 Local OAuth, 1 MCP diagnostics, 2 MCP HTTP, 1 OAuth, 5 Native Workers, 12 Project/Workspace). After adding explicit production-target rejection and created/cancelled audit assertions, 16 targeted tests passed again with actual independent read-only MCP SDK 1.32.2 HTTPS fixtures enabled. Native Runner selected suites: 17 passed, 0 failed (6 Workspace, 7 Scoped Admission, 4 Job Receipts); one dedicated kernel-isolated native read-worker test was ignored in this invocation (existing managed integration remains covered by Hub regression). Both Rust format checks and git diff --check passed. Existing Rustls deprecation warning remains. No frontend or live production migration, service restart, worktree or laptop changes.

## Remaining

ALPHA-05B: dedicated mutation-specific native worker boundary (pinned local approved root, operation-specific Landlock/seccomp/cgroup policy and exact commit/unknown/cancellation semantics), durable journal and actual fault tests. ALPHA-05C: managed mTLS mutation lane with scoped local consent and current authority revalidation at commit, distinct authenticated receipt reconciliation; explicit first-party OAuth scope and actual authorized MCP-to-Runner write/edit acceptance. ALPHA-05D: bounded list_directory, create_directory and no-overwrite move, then operation-specific ALPHA-08/10 gates. Production mutation must remain disabled until these pass. External AI linking/staging remains independently open. No unrestricted deletion/bulk transfers.
