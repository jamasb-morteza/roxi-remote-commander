# Roxi Remote Commander — Roadmap

Primary P0 product gate: replace Remote Desktop Commander with real project-centric MCP remote file and process execution across authorized machines. Hub/Runner architecture, independent concurrent accounts, scoped audit, safety and request-count quota support this goal. See ADR-0007 (product direction), ADR-0004/0005/0006 (isolation, monitoring and quota).

## Internal Alpha — v0.1.0-alpha.1 (P0 release train)

Goal: an invitation-only Linux-first company pilot for real developer/AI-client workflows on explicitly authorized non-critical workspaces. This release train takes priority over nonessential feature expansion. The original RC roadmap below remains authoritative for implementation detail and historical evidence; ALPHA identifiers are release gates, not replacements or duplicate implementations. No milestone is complete without recorded acceptance evidence.

Baseline (2026-12-08, commit `a0c33bb`): production database and 16 migrations provisioned on joolio-dev (192.168.50.73); private PKI and isolated Managed Transport active on loopback 18741/18742; local TLS 1.3 hostname validation and rejection of missing client certificates passed. Production web panel, external ingress, end-to-end enrollment, operational remote MCP tools and sustained acceptance remain open. Development web remains on 18740. Do not enable remote execution merely to unblock a release gate.

Status reconciliation (2026-12-10, source `dd7212c`): checked items denote completed implementation or explicitly bounded acceptance, not unrestricted production readiness. Evidence: `docs/deployment/alpha-external-ingress.md`, `docs/deployment/alpha-web-production.md`, `docs/acceptance/alpha-06b-managed-read-pilot.md`, `docs/acceptance/alpha-08a-rootless-worker-lifecycle.md`, `docs/acceptance/alpha-08b-native-isolated-read-workers.md`. Both repositories and remote main were at dd7212c; active web release alpha01-d33d1c9, HTTPS /up 200, web/worker/scheduler/transport and laptop user Agent service active. Historical test evidence reviewed, not rerun. No production execution enabled.

### Phase 1 — Deploy and connect

- [ ] ALPHA-01 (P0): Production Web Deployment (RC-03/04A/11).
  - [x] Separate production web, queue and scheduler services, configuration, secrets, runtime identity and writable state; preserve development services and database isolation. Operator activated release 147b93e and applied migration 17; all Alpha services active.
  - [x] Build release backend/frontend assets and verify deployed health and migration status: alpha01-d33d1c9 manifest validated, all 19 migrations recorded applied in ALPHA-03C, HTTPS /up 200 rechecked on 2026-12-10.
  - [ ] Complete live local account registration/login forms and administrator verification acceptance. Google login and One Tap are deferred to Post-Alpha by product decision (ADR-0009).
  - [x] Configure HTTPS for `commander.roxivia.ir` through existing CaddyUI; deployed HTTPS /up 200 and bootstrap verified from LAN.
  - [ ] Complete live session/CSRF, trusted proxy negative probes, external HTTPS acceptance and rollback/restart verification.
  - [x] Implementation/preflight: dedicated service units and runtime identity, restricted PostgreSQL role template, root-only versioned deployment and rollback scripts, production registration gate and CLI account provisioning, exact proxy/host policy, isolated frontend build and deployment runbook. Targeted Rust regression: 10 passed (4 unit, 6 identity/organization); TypeScript and frontend build passed, all 28 manifest-referenced files present.
  - [x] Historical optional Google-only implementation (not the Alpha identity path): official GIS button + One Tap, explicitly invited accounts only, pinned Google subject, RS256 signature verification using fixed Google JWKS, authoritative verified email, nonce and atomic replay denial, disabled password/email-verification routes, optional Resend mode, forward-only migration. 15 targeted Rust tests passed; production migration applied, live provider acceptance remains open.
  - [x] Local password registration/login without SMTP or Google: explicit local mode, no fake verification links, manual operator identity verification with password rotation, protected workspace creation, optional Google UI and actionable provider error. 16 targeted tests passed. No new migration.
  - [ ] Complete remaining deployment acceptance checklist in docs/deployment/alpha-web-production.md, including live account/session checks, queue probe and rollback; current release and health recorded above.
- [ ] ALPHA-02 (P0): Zero-Touch Agent Enrollment (RC-04B/C/E, RC-06A.3).
  - [x] ALPHA-02A: browser-link pairing and signed status polling. Ten-minute single-use approval, separate claim/status proofs, verified account and explicit organization selection, terminal fingerprint comparison, bounded client polling and local cancellation, HTTPS-only production opt-in, anonymous pending enrollment cap and abandoned-request pruning. Implemented without schema changes; 24 targeted Rust tests passed (8 unit, 6 profiles, 3 credentials, 5 native maintenance, 2 TLS agent fixtures). Historical implementation gate: superseded by ALPHA-03C controlled production enrollment activation.
  - [x] ALPHA-02B implementation: authenticated WebPKI discovery of validated public Root CA and distinct issuer/gateway origins; locally generated CSR digest signed before browser approval; atomic enrollment claim and exact initial certificate authorization; native issuer signs and agent verifies/imports/activates certificate. Existing renewal/replay lane retained. Migration 18 adds immutable-at-application-level enrollment commitment. Production migration and first LAN enrollment subsequently accepted in ALPHA-03C; genuine off-LAN acceptance remains open.
  - [x] ALPHA-02C implementation: atomic private local enrollment journal, signed exact managed claim receipt replay (24h, no approval extension), signed pre-claim cancellation, explicit original-owner reapproval of expired never-issued initial CSR, retry/resume after lost responses or restart, bounded same-UID daemon enrollment tasks without stopping existing profiles, standalone checksum-verified Linux user-service installer with explicit startup/linger. Migration 19 adds claimed-device receipt and cancellation state. Live multi-device and reboot acceptance remains open.
  - [x] Complete `roxi-agent connect` implementation and first real LAN acceptance: browser approval, signed claim, verified root bootstrap, CSR, certificate installation via connect-resume, explicit profile connection and authenticated heartbeat. Evidence: c0f3f4e / ALPHA-03C; off-LAN, reboot and multi-device acceptance remain open.
  - [x] Install and enable background Agent user service with linger on morteza-omarchi; controlled Agent restart and automatic reconnect accepted (c0f3f4e); active service rechecked 2026-12-10.
  - [ ] Complete headless enrollment and live independent multi-account/profile enrollment, actual reboot and concurrent recovery acceptance; cancel/expiry/retry implementation and user service already covered by ALPHA-02A/C.
  - [x] First actual CLI/browser/issuer/gateway path and partial claim recovery on LAN (ALPHA-03C).
  - [ ] Complete the full enrollment negative/concurrent/recovery acceptance matrix on the deployed path; existing targeted tests cover expired/replayed claims, account binding, signatures, tenant boundaries and recovery, but do not replace production acceptance.
- [ ] ALPHA-03 (P0): Edge and External Connectivity (RC-04C.2e.2, RC-05.2).
  - [x] ALPHA-03A implementation/preflight: confirmed public/internal DNS, native certificate SANs and CaddyUI shared HTTPS SNI support; added dedicated LAN-only socket-activated relays, exact proxy-source nft/UFW restriction, TLS identity/negative-auth checks, root-only enrollment configuration, migration/backup procedure and runbook. Built and verified the d33d1c9 web artifact.
  - [x] ALPHA-03B ingress deployment: relay sockets/firewall active; exact CaddyUI shared HTTPS SNI routes persisted (IDs 2 and 3), TLS passthrough verified on LAN and public-IP hairpin. Offline Root DER recovered from the original CA directory on morteza-omarchi; SHA-256 c541153338ba8e3faad07ff20b77c31785e5525c14c94d324836e7b49e06d435, self-signature and critical CA key usage validated. The offline Root plus extracted native leaf passed the transport verifier against loopback, proxy-manager LAN edge and public IP; workstation verified issuer 401 and gateway application rejection without a client certificate. Workstation is on the same 192.168.50.0/24 LAN, so genuinely off-LAN acceptance remains open. Five existing HTTPS probe results remained unchanged.
  - [x] ALPHA-03C production enrollment activation and first LAN agent acceptance (2026-12-09): all 19 migrations applied, protected DB backup, active alpha01-d33d1c9 and verified offline Root/HTTPS bootstrap. Operator approved the first real Agent on morteza-omarchi; durable claim succeeded. Production PostgreSQL log confirmed permission denied for agent_profiles (FOR SHARE). DBA applied tested generated-column row-lock grants from 728aba8; same profile resumed and received/installed its seven-day client certificate without re-enrollment. User systemd service enabled, Linger=yes, verified mTLS WSS and matching heartbeat ACK (Online), then controlled Agent service restart with new PID and successful automatic reconnect/ACK. Remote execution remains disabled. No Caddy or server restart. Genuine off-LAN, renewal/revocation, server restart, reboot and sustained multi-profile soak remain open.
  - [x] First real Agent restart and reconnect on LAN, same profile and verified heartbeat ACK (ALPHA-03C).
  - [ ] Verify genuine off-LAN Agent connection, live certificate renewal/revocation, server restart, host reboot, independent multi-profile reconnect and sustained soak.

### Current implementation priority (2026-12-11)
Next: **ALPHA-06B.3c.2b.2 — Combined isolated service topology, ingress & binary rollback (P0)**. ALPHA-06B.3c.2b.1 verified the shared native runtime lifecycle through independent HTTPS Web/MCP/Issuer/Gateway processes, seven restricted PostgreSQL roles, real Make/GCC and Git Agent jobs, archived Agent rejection/current Agent completion, and five-role exact ACL/history revoke/regrant. See docs/acceptance/alpha-06b3c2b1-shared-runtime-lifecycle.md. ALPHA-06B.3c.2a accepted four concurrent rootless application services with distinct host UIDs, enforced cgroup ceilings, private mounted credentials, controlled HTTP listener restart and drained rollback. See docs/acceptance/alpha-06b3c2a-rootless-application-isolation.md. ALPHA-06B.3c.1 verified four independent application PostgreSQL roles, real HTTPS local login/OAuth/MCP admission, native worker/scheduler, 24 actual privilege denials, listener restart and drained rollback with exact history. See docs/acceptance/alpha-06b3c1-restricted-application-staging.md. ALPHA-06B.3b accepted five real authenticated workloads with independent PostgreSQL issuer/gateway/job identities, full 47 framework/provider migrations, database-enforced login-role evidence, revoked-process sibling isolation, actual older Agent rejection and upgraded Agent execution, and drained privilege rollback with exact history. See docs/acceptance/alpha-06b3b-restricted-runtime-staging.md. The shared QA topology still uses owner-only fixture provisioning and a Gateway process with two scoped pools; combined OS/network isolation, complete route/maintenance ACL acceptance, deployment rollback and remaining mixed-version combinations are required before activation. External MCP linking, measured resource soak and off-host acceptance remain independent gates (ALPHA-06B.3/07/08/10). Preserve local accounts, deferred official Passport migration, and request-count quota independent of resources. TOOL-01 and TOOL-02 (optional MCP Code Mode) remain deferred.

- [x] ALPHA-03D (P0): Project Context & Multi-machine Routing — scoped development implementation and acceptance complete; docs/acceptance/alpha-03d-project-context.md.
  - [x] Existing project/workspace/binding/profile model reused; project-specific machine alias/role/environment/description and current authenticated-session status. Multiple machines per project and independent shared-machine project metadata.
  - [x] Grant-scoped discovery/context, three native MCP discovery adapters (testing fixture identity only), project-first deterministic resolution and pending routed read/search intent; explicit rejection of ambiguity/offline/unauthorized targets. Web metadata editor and machine/workspace selection.
  - [x] Two distinct installation/device fixtures in one project, shared device across projects, explicit grants, tenant isolation, immutable resolved-target history and exact replay/quota tests. 28 targeted regressions, TypeScript and isolated frontend build passed. Real physical Runner/production external MCP acceptance remains in ALPHA-06B.3/07/10.

### Phase 2 — Useful remote operations (security prerequisites apply)

- [ ] ALPHA-04 (P0): Remote Terminal and Process Management (RC-07/07A/09).
  - [x] Local operator fixed sandbox process pilot, bounded output/runtime, durable scoped terminal receipts and exact replay; RC-07.1/07.2 and ALPHA-08A. Not a generic remote terminal.
  - [x] ALPHA-04A: typed versioned fixed-recipe process contract and pending-only admission, explicit process.request credential and execute workspace grant, requested runtime/output bounds, actor-scoped request status/list/cancel, quota/replay/audit, immutable identity and SQL dispatch fence. Local approval is required by contract, not granted or implemented by admission. 50 isolated Hub/MCP regression tests passed, including independent SDK-enabled OAuth compatibility. See docs/acceptance/alpha-04a-process-contract.md.
  - [x] ALPHA-04B: native local fixed-recipe execution owner, explicit scoped local approval, pinned cwd and trusted executable identity, verified OS confinement, bounded output/runtime, cancellation, dedicated durable journal, actual owner crash and lost-worker recovery. 100 final test executions passed, including 16 actual native worker/fault tests. See docs/acceptance/alpha-04b-native-process-owner.md. No managed dispatch or production activation.
  - [x] ALPHA-04C: isolated development managed fixed-recipe process lane, explicit first-party authority and local consent, shared Scheduler/Daemon, real authenticated Runner and durable reconciliation. Production gates remain closed.
    - [x] ALPHA-04C.1: first-party OAuth process.request consent, immutable process account admission and originating grant binding, live origin recheck, no legacy request adoption, replay across access-token refresh, scope reduction and revocation tests. Still pending-only. See docs/acceptance/alpha-04c1-process-oauth-authority.md.
    - [x] ALPHA-04C.2: dedicated certificate-bound loopback managed process protocol, independent SQL lane, signed offer/claim and live origin/execute authority at GO, exclusive local native owner/TTY consent, typed bounded receipt, cancellation-before-GO, durable replay/unknown and real OAuth-to-native acceptance. 133 final test executions passed; see docs/acceptance/alpha-04c2-managed-process-pilot.md. Production and shared daemon remain disabled for this lane.
    - [x] ALPHA-04C.3: shared Scheduler/Daemon process lane ownership, fair multi-profile execution, overlapping workspace leases, actual revocation/cancellation/stalled-peer/crash recovery and mixed-lane development acceptance. See docs/acceptance/alpha-04c3-process-recovery.md.
      - [x] Scheduler admission foundation: explicit read/mutation/process lanes reuse the same capacity and workspace leases; process admission requires a locally registered root and disk reserve. Mixed-lane scheduler tests do not activate daemon dispatch.
      - [x] Opt-in shared Runner owner: queued consent is short-lived and rebound to the pinned root, operation and executable before claim. Real OAuth/mTLS/native acceptance verifies pending-without-claim, queued cancellation, fresh consent and successful dispatch through the shared scheduler. Daemon control, real mixed-lane fault acceptance and deployment remain open.
      - [x] Explicit isolated same-UID Daemon control: inspected scoped consent, digest and one-use confirmation, profile ownership fencing, interactive CLI approval and fixed-recipe execution. See docs/acceptance/alpha-04c3-local-process-daemon.md. Mixed live fault and restart acceptance still open.
      - [x] Startup Process journal recovery and same-UID bounded reconcile, lost GO/completion replies, stalled Check, real daemon SIGKILL/restart, actual pre-GO cancellation and independent live Process/Read plus Process/Mutation revocation. 155 successful test executions across configurations (including seven fault scenarios and one base managed integration). Full Claim reply loss through actual lease expiry is recorded separately under ALPHA-10; other release/production acceptance remains open.
  - [x] ALPHA-04D: scoped fixed-recipe development output, permitted interaction/termination, bounded streaming/cursors and lifecycle acceptance. General operational process tools and production readiness remain open under ALPHA-04.
    - [x] Durable terminal output pages with scoped MCP cursors and generic-result scope fence. See docs/acceptance/alpha-04d-process-output.md. No live stream or new interaction semantics.
    - [x] ALPHA-04D.1: bounded observed stdout before verified terminal receipt, authenticated append and replay fences, independent bounded publisher, stable cursor across live tail/terminal/reconnect, actual native output ACK loss and negative policy acceptance. 146 successful executions across final configurations; see docs/acceptance/alpha-04d1-live-process-output.md.
    - [x] ALPHA-04D.2: scoped post-GO remote stop and typed continue on an explicitly consented hold probe, current original-grant authorization, verified native stop/timeout, revocation, supersede, poll loss and restart reconciliation. Seven dedicated scenarios and 153 successful test executions; TypeScript and isolated frontend build passed. See docs/acceptance/alpha-04d2-scoped-process-control.md.
    - [x] ALPHA-04D.3: reviewed dual-stream probe, independent live/terminal cursors and truncation, scoped durable SQLite spool, coalescing one-slot backpressure, actual native and managed crash/ACK-loss/revocation acceptance. 157 successful final test executions; see docs/acceptance/alpha-04d3-two-stream-spool.md. No unrestricted shell or host PID.
  - [ ] Scoped start/read-output/interact/kill/list process tools, bounded streaming output, cancellation, timeouts, durable receipts and explicit approval for sensitive operations.
    - [x] ALPHA-04E.1: actual read-only Composer/NPM JSON manifest audit, scoped kill_process, interact_with_process alias, explicit local consent, fixed 128-byte report and migrated durable spool, actual managed streaming/loss/stop acceptance. 155 successful final test executions; see docs/acceptance/alpha-04e1-operational-manifest-and-process-tools.md.
    - [x] ALPHA-04E.2: scoped managed development executable/argv execution with locally approved image and pinned workspace, actual sandboxed Git/Make/GCC build/test, bounded durable UTF-8 stdout/stderr, real exit status, stop and exact orphan recovery. Eight dedicated real authenticated scenarios passed (seven actual workloads plus negative protocol acceptance). See docs/acceptance/alpha-04e2-managed-executable-execution.md and the historical local foundation. Production, unrestricted terminal semantics and ambiguous create recovery remain open.
  - [ ] Enable only after the relevant ALPHA-06/08 isolation and admission controls and ALPHA-10 negative tests pass; deny privileged/destructive operations by default.
- [ ] ALPHA-05 (P0): Remote Filesystem Management (RC-08/09).
  - [x] Local pinned-root read/search, revision-guarded atomic edit/create and escape/concurrent-write tests (RC-08.1/08.2); confined managed read/search in development (ALPHA-08B). Remote writes and other filesystem contracts remain open.
  - [x] ALPHA-05A: revision-guarded typed local Write/Edit, exact literal-match edit, operator-only JSON CLI, explicit write capability and dedicated test credential scope, actual isolated MCP pending-intent admission, quota/replay/audit, fail-closed read-lane and DB dispatch fences. See docs/acceptance/alpha-05a-mutation-contract-and-admission.md.
  - [x] ALPHA-05B: scoped local native mutation worker and operation-specific OS policy, pinned local approved parent, durable authorization before side effects, cancellation/unknown/replay, separate journal and real pre-GO child death/root replacement and post-GO lost-receipt tests. See docs/acceptance/alpha-05b-native-mutation-worker.md; managed and production acceptance remains open.
  - [x] ALPHA-05C: isolated development managed mTLS mutation integration and shared execution ownership; production gates remain closed.
    - [x] ALPHA-05C.1: actual isolated MCP-to-Runner Write/Edit, separate mTLS mutation protocol, signed local consent, current-authority one-use commit, cancellation fence, durable journal and receipt replay; explicit first-party OAuth write-scope admission and local operator CLI. See docs/acceptance/alpha-05c1-managed-mutation-pilot.md.
    - [x] ALPHA-05C.2: shared scheduler and managed daemon integration/acceptance. Production gates remain closed.
      - [x] ALPHA-05C.2a: shared fair Scheduler and pinned workspace overlap leases for native reads and mutations, bounded queued consent and claim, explicit same-UID daemon pilot with reusable mutation session, terminal receipt replay and pre-commit cancellation checks. Real mixed independent/shared-root admission and daemon acceptance. See docs/acceptance/alpha-05c2a-shared-mutation-daemon.md.
      - [x] ALPHA-05C.2b: authenticated mixed-lane recovery and final fault acceptance.
        - [x] Actual first-party OAuth PKCE token through MCP and native Write/Edit, explicit same-profile idle lane switch, bounded pre-commit authority checks, current-grant revocation and cancel ACK, lost authorization/completion replies, stalled Check, authenticated unknown/receipt reconciliation and real native pre-GO parent death. See docs/acceptance/alpha-05c2b-authenticated-mixed-lane-recovery.md.
        - [x] Durable anonymous-inode staging ownership, bounded exact-identity orphan recovery and real post-GO crash/name/root replacement tests, default-stack fixture refactor and late cancellation/receipt race recovery. 114 successful test executions across configurations. See docs/acceptance/alpha-05c2b-final-recovery.md. Production gates remain closed.
  - [x] ALPHA-05D: bounded list_directory, create_directory and no-overwrite move; scoped development implementation and acceptance complete. Production activation remains gated.
    - [x] ALPHA-05D.1: bounded nonrecursive listing, one-directory creation, same-parent regular single-link file/empty-directory no-overwrite move; SQL mutation-lane fence, exact receipts, operation-specific native isolation, race/unknown/replay tests, real managed local OAuth execution and independent SDK regression. 118 main test executions plus four SDK-enabled repeated tests passed; see docs/acceptance/alpha-05d1-bounded-directory-operations.md.
    - [x] ALPHA-05D.2: same-workspace cross-parent file and safe subtree move, independently pinned parents, Landlock REFER and ordered dirfd/flags seccomp policy, bounded 256-node/16-depth validation, both-parent race rejection, durable unknown/replay, actual OAuth/mTLS native acceptance and SDK-enabled regression. 119 successful test executions. See docs/acceptance/alpha-05d2-cross-parent-move.md. No cross-workspace or cross-filesystem movement; large trees, deletion and bulk transfer remain deferred.
  - [x] Scoped development filesystem traversal, symlink/race escape, cross-workspace access, concurrent edit, cancellation, audit and replay acceptance (ALPHA-05A–D). Production readiness, actual cross-mount fixture and power-loss/off-host acceptance remain open under ALPHA-06B.3/08/10; defer unrestricted deletion and bulk transfer until separately approved and tested.
- [ ] ALPHA-06 (P0): Multi-Agent and Multi-Project Execution (RC-04D/E, RC-05A, RC-06A/B, RC-07B).
  - [x] ALPHA-06A: hierarchical profile-first/project-second fair admission, aggregate host/profile/project/actor queue caps, explicit locally registered scope-bound pinned workspace roots, conservative exclusive overlap leases across profiles and root-replacement denial. 7 new and 18 regression tests passed. Originally cooperative in-process admission; subsequently wired into the explicit managed read Daemon pilot in ALPHA-06B.2b, with isolated read workers in ALPHA-08B.
  - [ ] ALPHA-06B: durable local execution supervision and native dispatch integration.
    - [x] ALPHA-06B.1: scoped read/search supervisor, pinned local workspace grants, strict one-time durable acceptance, two bounded concurrent workers, scoped job/workspace/profile cancellation, slot retention through actual worker join, startup journal recovery and authenticated receipt replay. Existing explicit local read-intent CLI uses the supervisor; the daemon owns/reconciles startup journal state without re-execution and fences rejected profiles. HTTPS fixture validates claim signature, lost completion response, wrong dispatch denial, and exact receipt replay. No production dispatch enabled.
    - [x] ALPHA-06B.2: bounded development-only managed transport integration: job delivery/receipt lane, owner consent, admission, session/lease fences, scoped cancellation ACK and opt-in native isolated read/search lifecycle. Real simultaneous independent profiles against loopback managed mTLS Gateway/PostgreSQL verified (e32caae, 990abf7, 7a02dfc). Production readiness is separately tracked in ALPHA-06B.3; no production job dispatch.
      - [x] ALPHA-06B.2a: explicit testing-only mTLS read lane, typed offer/claim/check/complete/cancel-ack protocol, PostgreSQL current-session and authorization fences, managed claim session binding, cancellation request audit and terminal acknowledgement; native pilot driver connects multiple managed profiles to one durable read supervisor. Real mTLS/PostgreSQL integration demonstrates concurrent independent scoped reads and sibling progress during cancellation. Ordinary heartbeat protocol remains compatible.
      - [x] ALPHA-06B.2b: explicit loopback development Daemon pilot, same-UID consent controls and one-time expiring confirmation, per-profile network tasks, host admission, short-lived authority fencing, bounded journal reconciliation, managed receipt replay after omitted local ACK, stale-session and revoked-grant rejection, and isolated PostgreSQL 18 upgrade/role-grant acceptance. 51 native and 22 server regression tests passed.
    - [ ] ALPHA-06B.3: production readiness gate (ALPHA-08/10 dependencies): real stalled-peer and in-flight revocation/fault-injection acceptance, independent worker OS resource limits, reviewed role grants and staged upgrade against deployment topology, real external multi-account acceptance. Keep normal production Daemon and Gateway heartbeat-only until these gates pass.
      - [x] ALPHA-06B.3a: isolated job-lane role matrix, effective ACL drift fence, actual SQL shape/row-lock and transition verification, migration-failure rollback, backup restore, privilege revoke/regrant and concurrent OAuth revocation. Three prior SQL regressions passed. See docs/acceptance/alpha-06b3a-operational-role-and-upgrade.md.
      - [x] ALPHA-06B.3b: scoped QA staged issuer/gateway/job login identities, full 47 migrations, actual authenticated restricted Gateway/Runner execution with PostgreSQL session_user evidence, mixed read/mutation revocation, actual old Agent to new Agent upgrade and drained privilege rollback. See docs/acceptance/alpha-06b3b-restricted-runtime-staging.md.
      - [ ] ALPHA-06B.3c: restricted web/MCP/worker/scheduler roles, separate staged service processes and credential topology, service deployment/rollback and remaining mixed-version combinations. Production activation remains gated.
        - [x] ALPHA-06B.3c.1: disposable QA four-role application topology, real HTTPS login/OAuth/MCP, native diagnostic worker and maintenance scheduler, privilege negatives, restart and history-preserving drained ACL rollback.
        - [ ] ALPHA-06B.3c.2: integrate issuer/gateway/jobs and application processes in one staged topology; independent service UIDs, private credential delivery without argv secrets, resource limits, production-like ingress, complete Web/worker/maintenance ACL acceptance, repeat grant and release rollback, remaining mixed-version combinations.
          - [x] ALPHA-06B.3c.2a: four concurrent rootless application service UIDs, actual cgroup CPU/RAM/PID ceilings, private role credential mounts, verified login/MCP/worker/scheduler, bounded HTTP shutdown/restart and drained rollback; host regression.
          - [ ] ALPHA-06B.3c.2b: independent issuer/gateway/jobs processes integrated with the restricted application topology, real ingress/network boundaries, full application/maintenance ACL review, regrant and mixed-version service release rollback.
            - [x] ALPHA-06B.3c.2b.1: shared database native service lifecycle; actual Web OAuth, MCP admission, mTLS Agent, signed GO, Make/GCC and Git receipts, actual archived Agent rejection/current Agent execution and MCP terminal streams, seven login-role evidence lanes, five-role ACL rollback/regrant and history preservation.
            - [ ] ALPHA-06B.3c.2b.2: combine rootless service isolation with shared transport, distinct transport process credentials, ingress/network isolation, complete application/maintenance ACL review and binary release rollback.
  - [x] Independent account/profile/project routing, concurrent bounded read/search workers, fair admission mechanism, workspace leases, scoped journals, restart reconciliation and sibling isolation in explicit development pilot (ALPHA-06A/B.2, ALPHA-08B).
  - [ ] Production acceptance of independent routing, measured fairness and isolated workloads (ALPHA-06B.3/08C/08D/10).
  - [ ] Demonstrate real simultaneous workloads from independent accounts/projects, not only diagnostic fixtures.
- [ ] ALPHA-07 (P0): Real MCP Integration (RC-02B.2, RC-10A).
  - [x] Native Laravel Rust MCP diagnostics provider, stdio/HTTP fixtures and simulated OAuth multi-client/revocation tests; operational tool denial verified (RC-02A, RC-10A.1/10A.2). No real external client or operational MCP enabled.
  - [ ] Native MCP with first-party authorization for existing local accounts and an external eligible client (ChatGPT where supported); explicit device/project selection and per-tool scopes.
  - [ ] Verify concurrent independent clients, revocation and cross-tenant denial; publish only tools whose operation and security gates have passed.
  - [ ] Extend ALPHA-08C request-count admission to every newly exposed operational MCP tool, including direct operations without remote_job_intents; verify external client replay, quota and isolation. Internal lifecycle/telemetry stay unmetered.
  - [x] Project-first discovery adapters: list_projects, get_project_context, list_project_machines (ALPHA-03D, testing-scoped fixture identity only); explicit project/machine/workspace resolver and pending intent audit implemented.
  - [x] ALPHA-07A: isolated authenticated project-aware MCP Read/Search vertical slice. Scoped short-lived random account credentials (not OAuth), actual MCP HTTP router, quota-aware routed intent, explicit local consent, real managed mTLS Runner sockets, native isolated read/search worker, bounded result retrieval and cancellation. See docs/acceptance/alpha-07a-authenticated-mcp-read-pilot.md.
  - [ ] ALPHA-07B: real OAuth and external client acceptance.
    - [x] ALPHA-07B.1: reviewed isolated RFC 7662 resource-server adapter and explicit subject-account mapping, actual Keycloak 26.8.2 HTTPS authorization code/S256 PKCE, wrong verifier/code replay rejection, scoped MCP admission, issuer/audience/signature/expiry/scope and provider/local revocation acceptance. 35 targeted regression and 2 explicit provider tests passed. See docs/acceptance/alpha-07b-oauth-resource-server.md.
    - [ ] ALPHA-07B.2: MCP client OAuth compatibility and external acceptance.
      - [x] ALPHA-07B.2a: native tool OAuth securitySchemes metadata and JSON mirror, native error Reply challenge, exact resource endpoint/origin and RFC 9728 metadata, actual independent MCP SDK 1.32.2 Streamable HTTP over isolated TLS with controlled provider fixture, scoped discovery/read intent/replay/quota/status/cancel. No package fork. See docs/acceptance/alpha-07b2-mcp-client-compatibility.md.
      - [x] ALPHA-07B.2b: scoped first-party local-account OAuth pilot using provisional laravel-rust-oauth 0.2.0 and laravel-rust-api-tokens 0.4.0, consent/connection UI, registered public client, S256 PKCE, exact redirect/resource, real scoped tokens, code and refresh reuse revocation, actual independent SDK loopback TLS with Roxi-issued tokens. 23 targeted tests passed. No mandatory external IdP. Explicit testing builder only; see docs/acceptance/alpha-07b2-local-mcp-oauth.md.
      - [ ] ALPHA-07B.2c: eligible external AI chat linking and deployment readiness.
        - [x] ALPHA-07B.2c.1: isolated first-party SDK code exchange/refresh/revoke over TLS, CSRF negative test, no-store/frame/referrer policy and throttles, exact registered callback/issuer and trusted client/binding lifecycle, serialized PostgreSQL live-grant cap. See docs/acceptance/alpha-07b2c-first-party-client-readiness.md.
        - [ ] ALPHA-07B.2c.2: real browser consent/session/security, package concurrency/error/audit review, deployment operator interface/roles and isolated staging profile, eligible external AI chat connection over gated HTTPS. DCR/CIMD only where required and reviewed. Production gates remain closed.
  - [ ] ALPHA-07C: staged operational read/search deployment and ALPHA-06B.3/10 fault and multi-machine acceptance; production stays closed until applicable security gates pass.
  - [ ] Initial 16-tool target: list_devices, get_system_info, start_process, read_process_output, interact_with_process, kill_process, list_processes, read_file, write_file, edit_file, list_directory, create_directory, move_file, start_search, get_search_results, stop_search. Names are target contracts, not a claim of implemented compatibility.
- [ ] ALPHA-08 (P0): Resource Limits and Worker Isolation (RC-06B/C/D, RC-07B).
  - [x] ALPHA-08A: bounded rootless local sandbox lifecycle, two cross-process per-UID slots, crash fences, disk/memory reserve, exact local image identity, runtime cleanup checks and bounded capture; real cgroup v2 CPU throttling, PID denial, memory OOM counter, tmpfs capacity, timeout and independent cancellation acceptance. Historical pilot full-isolation check rejects missing I/O delegation and persistent storage quotas; this is not the revised product quota requirement (ADR-0006). No network dispatch enabled.
  - [x] ALPHA-08B: opt-in native read/search subprocess backend integrated with the scoped supervisor and loopback managed Daemon pilot; user systemd cgroup v2 limits verified by parent, Landlock ABI 4 and seccomp allowlist before GO, SCM_RIGHTS pinned directory and Store lock handoff, reaping and empty-scope verification, cancellation and real parent-crash/unknown journal acceptance. 54 regular native tests, 3 real fault tests, 1 isolated supervisor test, 1 real managed mTLS integration and 22 server regression tests passed. Production and arbitrary remote operations remain disabled.
  - [x] ALPHA-08C: Request-count Quota and Usage Accounting (P0), replacing the earlier disk/I/O quota requirement per ADR-0006. Current read/search intent admission and scoped development acceptance complete; see docs/acceptance/alpha-08c-request-quota.md.
    - [x] Account-in-organization policy, configurable request allowance and UTC daily/weekly/monthly window, unlimited default, exact scoped replay, atomic PostgreSQL admission and durable intent ledger. Independent connection contention, rollback and account independence verified.
    - [x] Used/remaining/reset/exhaustion UI, trusted operator CLI and separate quota/capacity denial codes; scope, UTC boundaries, retry/replay and authorization verified. 26 targeted Rust tests passed, isolated PostgreSQL concurrency acceptance and frontend checks passed.
    - [x] CPU/RAM/disk/I/O measurements independent from quota; no filesystem quotas or delegated I/O throttling in request accounting.
  - [ ] ALPHA-08D: separate mandatory bounded concurrent-workload fairness, minimum monitoring overhead and stalled-worker/revocation acceptance (P0, operation-specific ALPHA-06B.3 dependency) from advanced capacity forecasts and performance optimization (Post-Alpha P1/P2). Do not require advanced capacity estimates to build the core MCP vertical slice.
  - [x] Native Rust read/search workers and local rootless sandbox pilot: OS-backed CPU/RAM/swap/PID/runtime limits, bounded output, network restrictions, host admission and disk reserve; real cgroup enforcement evidence for Podman, native kernel readback and confinement probes (ALPHA-08A/B).
  - [ ] Complete writable workspace confinement and safe execution policy, native bounded workload evidence and production acceptance (ALPHA-05/08D/10). Hardware limits are separate operator-selected safeguards, not request quota or mandatory filesystem-quota provisioning.
  - [ ] Prove operation-specific isolation, safe lifecycle, configured safety controls and fair concurrency under bounded measured workloads before enabling remote writes and terminal execution. Do not equate missing optional I/O/storage limits with request-quota exhaustion.

### Phase 3 — Observability and acceptance

- [ ] ALPHA-09 (P0): Live Monitoring and Request History (RC-06D, RC-09A, RC-11A).
  - [x] Local host/cgroup sampler and bounded history/alerts, diagnostic per-worker samples, scoped central monitoring and job result pages, scheduled retention and 24h rollups (RC-06D.1/2a, RC-09A.1, RC-11A.1–3). Production per-worker telemetry and live history acceptance remain open.
  - [ ] Production telemetry with authenticated profile scope, per-worker CPU/RAM/disk/I/O, active process/job views, request/result history, latency/error details, redaction, retention and audit attribution.
  - [ ] Verify history, reconnect gaps, tenant isolation and monitoring overhead with real workload measurements.
  - [ ] Show host total/free resources, per-client/profile/worker consumption, active/queued workload and measured capacity estimates (confidence and workload assumptions visible); distinguish connected clients from concurrent executing jobs. Never derive request quota from these metrics.
- [ ] ALPHA-10 (P0): Security and Integration Acceptance (cross-cutting RC gates).
  - [x] Isolated PostgreSQL test runner and OpenSSL 4-compatible expired TLS certificate fixture (dd7212c); full current regression remains open.
  - [x] Recorded scoped read/search pilot security and fault acceptance: session/grant fencing, explicit consent, replay, independent cancellation, confinement and crash-to-Unknown recovery (ALPHA-06B.2/08B). In-flight revocation, writable/terminal policy and production acceptance remain open.
  - [ ] Test authorization, tenant/project isolation, replay, revocation, path confinement, command policy, resource enforcement, failures/restarts, idempotency and secret redaction.
  - [x] Actual initial Process Claim response loss through complete 120-second lease expiry: no GO or local proof, restart replay rejected and one durable Unknown transition. See docs/acceptance/alpha-10-process-claim-expiry.md.
  - [ ] Remaining Process release acceptance: stalled OS I/O, mixed workload soak, resource overhead, and off-host/external-client acceptance. Review read/mutation launcher descriptor ownership. No production dispatch until these and applicable restricted-role/rollout gates pass.
  - [ ] Run relevant tests before enabling each feature; final full regression and real end-to-end acceptance before tagging. Critical security failures block release.
  - [ ] Production quota migration/role/rollout and quota-compatible rollback acceptance; no legacy binary bypass while operational admission is exposed (ALPHA-08C).

### Phase 4 — Package and pilot

- [ ] ALPHA-11 (P0): Installer and Release Packaging (RC-11).
  - [x] Versioned production web deployment scripts and standalone Linux Agent user-service installer with checksum verification; first installation/service startup verified (ALPHA-01/02C/03C). Full release packaging and rollback/upgrade acceptance remain open.
  - [ ] Linux-first versioned server/agent artifacts, verified checksum/signature, simple installer, uninstall/update/rollback, protected backup/restore and Persian operator/user docs.
  - [ ] Test fresh installation and upgrade on an isolated host. Create `v0.1.0-alpha.1` only after mandatory pre-release gates pass.
- [ ] ALPHA-12 (P0): Internal Company Pilot.
  - [ ] Invitation-only rollout to at least three authorized devices and three independent accounts, multiple concurrent workers and an eligible real MCP client; use non-critical workspaces initially.
  - [ ] Record feedback, incident owner, stop/rollback procedure and acceptance evidence; no public registration or customer deployment during Alpha.

### Execution policy and release criteria

Follow the current implementation priority above; ALPHA-01/02/03 remain open where deployment acceptance is incomplete. ALPHA-03D and the scoped operational MCP vertical slice take precedence over nonessential feature expansion. Phase 2 work may proceed in parallel but ALPHA-06/08 and operation-specific ALPHA-10 security gates must precede activation of ALPHA-04/05/07 capabilities. Do not bypass disabled production execution or exposure gates. Each milestone records actual tests, limitations and commit evidence; commit/push scoped changes on main without creating worktrees unless explicitly requested. Release requires working HTTPS panel, browser enrollment, external mTLS, approved remote operations, real MCP, independent accounts/workers, enforced resource limits, durable recovery, audit, request-count quota acceptance, and tested installer/rollback. ALPHA-12 records pilot acceptance after controlled release; any failure can stop rollout.

Post-Alpha (P1/P2): full Windows/macOS support, desktop GUI, mobile app, billing, public signup, HA/multi-region, full 33-tool compatibility, advanced capacity forecasting and autoscaling. Do not defer operation-specific security or isolation requirements to Post-Alpha.

### TOOL-01 — Managed Tools & Token-efficient MCP (Post-Alpha; ADR-0008)

- [ ] TOOL-01A: Tool registry, schema and scoped lifecycle.
- [ ] TOOL-01B: Custom project/organization tools and machine targeting.
- [ ] TOOL-01C: Approved script, HTTP and database adapters.
- [ ] TOOL-01D: Selective discovery and client compatibility.
- [ ] TOOL-01E: Composite tools/workflows, durable outcomes and nested request accounting.
- [ ] TOOL-01F: Structured bounded output, filtering, paging, result references and diffs.
- [ ] TOOL-01G: Permission, review, immutable versioning and revocation acceptance (security from first implementation).
- [ ] TOOL-01H: External MCP aggregation.
- [ ] TOOL-01I: Measured token, round-trip and latency analytics.
- [ ] TOOL-01J: Tool sharing/marketplace (optional later).

Do not implement TOOL-01 before the usable Alpha; current built-in tools and shared domain actions should remain clean and extensible without speculative abstractions.

### TOOL-02 — Optional MCP Code Mode (Post-Alpha P1; ADR-0010)

Planned feature: enable/disable Code Mode per installation and authorized organization/MCP connection. Direct remains default; optional Hybrid and Code Mode expose scoped on-demand tool discovery and sandboxed programmatic composition. Preserve current project-first admission, local approval, request-count quota and native Runner isolation. Read-only first; mutation/process composition requires separate acceptance. No arbitrary host shell, filesystem, network or credentials in the code runtime.

- [ ] TOOL-02A: opt-in settings, Direct/Hybrid/Code Mode compatibility, scoped discovery and threat model.
- [ ] TOOL-02B: Rust-owned isolated runtime feasibility, typed capability broker and bounded resource enforcement.
- [ ] TOOL-02C: read-only tool composition, filtering/aggregation, durable run and child audit, explicit nested request accounting.
- [ ] TOOL-02D: approval-aware mutation/process composition, durable suspension, cancellation and uncertain-outcome reconciliation.
- [ ] TOOL-02E: independent MCP client tests, sandbox/security acceptance, measured token/latency benefits and controlled rollout/rollback.

Depends on usable Alpha and relevant TOOL-01 foundations, not marketplace delivery. See docs/adr/0010-optional-mcp-code-mode.md. No implementation or production activation during current Alpha work.

## Original implementation roadmap (RC milestones)

- [x] RC-00: Import requested shadcn Laravel Rust React starter and record upstream revision.
- [x] RC-01: Analyze authorized Desktop Commander history and public source; sanitize fixtures; define compatibility contracts.
  - [x] RC-01A: Analyze 2,000 calls and inventory 33 tools; typed request contract for six observed tools and synthetic Rust contract tests.
  - [x] RC-01B: Draft contracts for all 33 observed tools, typed Rust protocol DTOs, 254 schema checks and 9 focused Rust tests.
- [ ] RC-02: Threat model, protocol, data model and client connection feasibility spike.
  - [x] RC-02A: Native Laravel Rust MCP provider, scoped read-only diagnostic tool, local JSON-RPC stdio and route exposure smoke tests.
  - [ ] RC-02B: Threat model, durable protocol/data model, and authenticated external-client feasibility tests.
    - [x] RC-02B.1: Device transport, pairing, job journal, security and PostgreSQL model design; Rust heartbeat/session validation spike (6 tests).
    - [ ] RC-02B.2: Authenticated external MCP feasibility test with approved isolated endpoint, identity provider and eligible client; coordinate with RC-04/RC-10.
      - [x] RC-02B.2a: In-process HTTP diagnostic provider test with fixture verifier, resource metadata, scope/origin denial and production route gate.
      - [ ] RC-02B.2b: Real OAuth validation, external client connection and expanded protocol regression; see docs/security/mcp-client-feasibility.md (in-process OAuth IdP simulator verified).
- [x] RC-03: Isolated PostgreSQL development/test, 3 base migrations, 18 Rust tests, native database queue probe, and running local web/worker services.
- [ ] RC-04: Authentication, organization and device enrollment/revocation.
  - [x] RC-04A: Laravel Rust session auth, signed verification, organization membership/invitations, RBAC and shadcn pages.
  - [x] RC-04B: PostgreSQL enrollment/approval/Ed25519 proof/revocation actions and protected UI; 32 regression tests, 3 new migrations.
  - [ ] RC-04C (depends on RC-04D/E): Device credential issuance/rotation and agent-facing authenticated pairing transport, live revocation integration; actual mail and browser verification remain release gates.
    - [x] RC-04C.1: Isolated pairing API, key-possession challenge, short-lived device credential rotation/revocation; 2 integration tests, 43 total regression tests.
    - [ ] RC-04C.2: Production TLS/mTLS transport, retention/rate limits, key rotation/recovery and actual agent live revocation; coordinate with RC-05/06A.
      - [x] RC-04C.2a: Expired challenge/credential retention pruning (`prune_credentials`) verified in PostgreSQL.
      - [x] RC-04C.2b: Local mTLS PKI issuance script (`deploy/scripts/issue-mtls.sh`) and TLS 1.3 client-certificate verification test (`mtls_tls13_requires_valid_client_certificate`).
      - [x] RC-04C.2c: Device-scoped mTLS certificate pins, mandatory peer verification on actual Testing Gateway, bearer binding/downgrade prevention, independent live certificate revocation (13 targeted regression tests).
      - [x] RC-04C.2d: Native per-profile CSR/key storage, explicit offline approved issuance, immutable certificate staging, atomic pin rotation, actual Agent mTLS reconnect with sibling unaffected, and local daemon certificate controls (Testing/manual pilot).
      - [ ] RC-04C.2e: Production issuer/approval/renewal and recovery, expiry monitoring, certificate-bound HTTPS credential API and deployment; complete RC-05.2 real external acceptance.
        - [x] RC-04C.2e.1: Native intermediate CA issuer, signed owner-approved CSR and durable issuance replay, automatic renewal/recovery, certificate-bound HTTPS credentials and WSS, profile expiry monitoring, opt-in deployment templates; real loopback TLS and PostgreSQL acceptance passed.
        - [ ] RC-04C.2e.2: Production PKI/service identities, TLS-passthrough ingress, persistent daemon soak and external acceptance remain release gates.
          - [x] Apply migrations 020001/020002 to the development PostgreSQL database after a verified pre-migration dump.
          - [x] Atomic certificate revocation consumes pending approvals, challenges and credentials; database trigger closes sessions; actor-attributed revocation audit is durable.
          - [x] Per-device challenge creation limit (10/minute), five failed proof attempts per challenge, approval limit (5/minute), and issuance limit (3/hour).
          - [x] Dedicated transport PostgreSQL role SQL, OS-account provisioning script, hardened systemd unit and offline-root PKI ceremony documented.
          - [x] Targeted TLS/issuer integration, credential, worker, frontend and compatibility checks pass.
          - [x] Reproducible online CSR generation and offline Root signing scripts with exact CSR SHA-256 approval, fixed intermediate/server extensions and no Root-key transfer.
          - [x] Public PKI installation helper with Root/Intermediate path validation, dual-DNS SAN/serverAuth validation, key-pair matching and stopped-service guard.
          - [x] Managed transport activation preflight enforces 32-byte APP_KEY, dedicated PostgreSQL role, no DB routing overrides, fixed loopback listeners, key ownership/modes and certificate expiry.
          - [x] Documented L4/SNI TLS passthrough with a same-host HAProxy TCP example; explicitly rejects ordinary TLS-terminating HTTP reverse proxy for mTLS.
          - [x] Offline Root generation is encrypted-at-rest; server TLS identity rotation has a staged CSR/key path and explicit offline signing/activation flow.
          - [x] Provision offline production Root CA, online Intermediate/server identity and dedicated production DB secret on joolio-dev; local PKI validation passed.
          - [x] Configure DNS/SNI TLS-passthrough ingress; persistent CaddyUI routes, LAN and public-IP hairpin TLS identity/negative authentication verified (ALPHA-03B/C).
          - [ ] Verify ingress from a genuinely off-LAN client (ALPHA-03).
          - [x] Activate isolated production transport; local TLS 1.3 hostname verification and missing-client-certificate rejection passed on 2026-12-08.
          - [ ] Complete external client acceptance plus persistent multi-profile daemon soak (ALPHA-03).
  - [x] RC-04D (P0): Project/workspace domain, explicit project memberships, pending grants and scoped device bindings; 4 PostgreSQL tests, 36 total regression tests; local approval/runtime gates remain later.
  - [x] RC-04E (P0): Account profiles, tenant-scoped installation grouping and independent enrollment identity/revocation; 5 PostgreSQL tests, 41 total regression tests; real credentials, transport and local supervisor remain RC-04C/05/06A.
- [ ] RC-05: Secure outbound device connection, heartbeat and reconnect.
  - [x] RC-05.1 (P0): Isolated TLS 1.3 WebSocket relay, durable PostgreSQL sessions, heartbeat and live revocation; 3 integration tests, 47 total regression tests.
  - [ ] RC-05.2 (P0): Production transport integration, mTLS/credential deployment, cleanup and resilience/load gates.
    - [x] RC-05.2a: Stale open session idle-timeout cleanup (`prune_sessions`) verified in PostgreSQL.
    - [x] Production mTLS/credential deployment and first LAN Agent connection/reconnect accepted (ALPHA-03C, c0f3f4e); external resilience/load/renewal gates remain under RC-05.2.
  - [x] RC-05A (P0): Independently fenced profile connections and reconnect.
    - [x] RC-05A.1: Real simultaneous profile sockets, independent reconnect/revocation fencing and bounded reconnect policy.
    - [x] RC-05A.2: Automatic per-profile client reconnect and journal reconciliation with RC-06A.
      - [x] RC-05A.2a: Standalone TLS heartbeat client and independent automatic reconnect against a loopback protocol fixture.
      - [x] RC-05A.2b: Actual server credential renewal and durable journal reconciliation on reconnect.
      - [x] RC-05A.2c: HTTPS signed pairing/credential refresh adapter and fixture test, per-profile renewal in daemon; actual joined server transport pending.
      - [x] RC-05A.2d: Actual native agent client library joins real Laravel Rust TLS gateway; two profiles and independent revocation verified in PostgreSQL Testing.
- [ ] RC-06: Rust agent core, capability and local policy enforcement.
  - [ ] RC-06A (P0): Native Rust multi-profile supervisor and scoped journals.
    - [x] RC-06A.1: Standalone native agent binary, protected local profile/key store and CLI.
    - [x] RC-06A.2: Profile/project/workspace/actor-scoped SQLite acceptance journal and Unknown restart recovery.
    - [ ] RC-06A.3: Provisioned profile credentials, daemon/installer, persistent state and server reconciliation.
      - [x] RC-06A.3a: Local opt-in profile binding/trust, foreground daemon, graceful shutdown, persistent monitor, service template and HTTPS fixture.
      - [x] RC-06A.3b: Owner-only Unix socket and per-profile live connect/disconnect/retry controls; daemon/unenrolled rejection test.
      - [x] Durable enrollment journal, managed certificate provisioning, Linux user installer, first real Agent service and reconnect (ALPHA-02C/03C); managed read receipt reconciliation in development Daemon (ALPHA-06B.2b). Parent remains open for external/production reconciliation and recovery acceptance.
  - [ ] RC-06B (P0): Multi-project worker pools, fair bounded scheduling and host admission.
    - [x] RC-06B.1: Bounded fair scheduler, scoped slots and concurrent trusted diagnostic pool (4 projects / 8 probes).
    - [ ] RC-06B.2: Production isolated execution workers and resource-aware fair scheduling under measured load.
      - [x] RC-06B.2a: Four real bounded native diagnostic subprocesses, distinct cgroups and 715ms serial / 202ms parallel fixture benchmark.
      - [x] Scoped hierarchical admission, durable read/search execution and bounded native workers in explicit managed development pilot (ALPHA-06A/B.1/B.2, ALPHA-08B). Parent remains open for measured production workload fairness and acceptance.
  - [ ] RC-06C (P0): OS isolation, resource enforcement (CPU/RAM/swap/PIDs/I/O/storage) and workspace conflict coordination.
    - [x] RC-06C.1: Read-only cgroup capability/limit inspection, canonical-root overlap probe and real transient CPU/RAM/swap/PID setting readback.
    - [ ] RC-06C.2: Isolated OS identity/sandbox, workspace leases, writable confinement and verified configured safety controls; I/O/storage metrics under RC-06D, optional operator hardware controls are not product quota (ADR-0006).
      - [x] RC-06C.2a: Actual rootless Podman read-only fixture isolation and kernel resource readback; I/O and write/quota gates remain.
      - [x] RC-06C.2b: Actual local rootless sandbox runner with pinned image, readonly workspace, bounded memory/CPU/PIDs/runtime/output; I/O/quota not verified.
      - [x] Bounded rootless lifecycle and real kernel enforcement (ALPHA-08A); confined native read/search workers, pinned FD handoff and crash recovery (ALPHA-08B). Historical I/O/storage enforcement was not verified; revised requirements in ADR-0006 separate optional host protection from request quota. Writable isolation remains open.
  - [ ] RC-06D (P0): Native Rust resource sampler, per-job/worker/project accounting, bounded telemetry spool and alerts.
    - [x] RC-06D.1: Real own-cgroup and host disk/memory sampler, bounded local SQLite history/batches, threshold alerts and CLI.
    - [ ] RC-06D.2: Dedicated per-worker/job accounting, persistent collector, scoped telemetry transport and overhead tests.
      - [x] RC-06D.2a: Measured diagnostic worker cgroups, independent host monitor history, alert transitions and HTTPS observation fixture.
- [ ] RC-07: Authorized terminal/process tools, persistent job lifecycle and bounded output.
  - [x] RC-07.1: Scoped durable local terminal receipts, bounded output and exact replay; generic terminal execution remains disabled.
  - [x] RC-07.2: Local operator sandbox process pilot and actual exit/output/timeout fixture.
  - [x] RC-07.3: Durable PostgreSQL read/search intents, explicit signed device consent, one-use lease, actual Agent library read and durable receipt; HTTP testing only in original milestone.
  - [x] Managed mTLS read/search pilot, owner consent and scoped cancellation/receipt reconciliation (ALPHA-06B.2); arbitrary terminal execution remains disabled.
- [x] RC-07A (P0): Native Laravel Rust queue worker, Rust device execution worker, job adapters, service lifecycle, restart/reconciliation and concurrency tests.
- [x] RC-07B (P0): Concurrent shared-host execution, resource/latency/overhead benchmarks and failure isolation.
- [ ] RC-08: Scoped filesystem and search tools; path confinement and atomic edits.
  - [x] RC-08.1: Local pinned-root openat2 read/search, SHA256 revision, bounded output and CLI; remote write/approval pending.
  - [x] RC-08.2: Local cooperative revision-guarded atomic edit/create, escape and concurrent-write tests; not remote write.
  - [x] Confined native read/search subprocesses integrated into managed development Daemon (ALPHA-08B); remote write and remaining filesystem contracts stay open.
- [ ] RC-09: Audit, approval and idempotency/reconciliation.
  - [x] RC-09.1: Scope-bound local transactional job audit/receipt events and replay rejection.
  - [x] RC-09.2: Central read intent/claim/receipt/Unknown audit, grant-scoped and signature-bound, exact duplicate result rejection/acceptance tests.
  - [x] Managed read cancellation audit and exact receipt replay across reconnect, durable Unknown recovery after owner crash (ALPHA-06B.2b/08B, development acceptance).
  - [x] RC-09A (P0): Scoped structured logs, resource metrics, retention/rollups and audit separation.
    - [x] RC-09A.1: Bounded device observation persistence, duplicate/conflict detection, authenticated ingestion and tenant-scoped overview.
- [ ] RC-10: MCP gateway and real client integration tests.
  - [ ] RC-10A (P0): Authorized multi-client shared-host acceptance suite and scoped MCP routing.
    - [x] RC-10A.1: Diagnostics-only MCP gate regression rejects all 33 operational/deferred/vendor tool names; no external OAuth or execution enabled.
    - [x] RC-10A.2: In-process simulated OAuth 2.1 IdP concurrent multi-client shared-host MCP acceptance and live revocation verified (external IdP/client remains gated).
- [ ] RC-11: Linux installer, service lifecycle, dashboard and release hardening.
  - [x] RC-11.1: Unprivileged Linux user-space installer (`deploy/scripts/install-linux.sh`) installing binaries (`~/.local/bin/`), systemd user units (`~/.config/systemd/user/`), and local mTLS PKI (`storage/local/mtls/`), verified on host.
  - [x] Standalone Agent user-service installer and first real installed user service (ALPHA-02C/03C); versioned web deployment active (ALPHA-01). Full release installer, upgrade/rollback and packaging acceptance remain open.

  - [ ] RC-11A (P0): Central and local resource/worker monitoring, project tiles, scoped live logs, metrics charts and alert history.
    - [x] RC-11A.1: Scoped central profile/session/observation page, test-only device telemetry ingestion, PostgreSQL integration and development migration verified.
    - [x] RC-11A.2: Project Job requests and private result pages, HTTP membership/grant tests and frontend build (read lane testing-only).
    - [x] RC-11A.3: Scheduled native maintenance commands (`roxi:prune-sessions`, `roxi:prune-credentials`, `roxi:prune-observations`), scoped 24h rollup HTTP endpoint and Monitoring UI integration.

Production web, managed transport and first Agent enrollment are deployed as documented above. General remote execution, production job dispatch and public MCP remain disabled pending Alpha gates.


### Deferred identity integrations (ADR-0009)
- [ ] AUTH-EXT-01 (Post-Alpha): optional Google OAuth/OIDC login and account linking; reuse existing implementation where applicable, verify provider and account-link security. No Google requirement for local accounts or MCP.
- [ ] AUTH-EXT-02 (Post-Alpha, optional): other enterprise IdPs including Keycloak; prior external-provider QA is retained, not a deployment prerequisite.

- [ ] AUTH-PASSPORT-01 (Deferred; when official Laravel Rust Passport is released and compatible): replace provisional community OAuth/API-token packages inside Identity/provider adapter; review official feature/security maturity, preserve local accounts and Principal/scopes/project-grant contract, migrate registered clients safely, revoke/re-consent incompatible tokens, prove PKCE/refresh/resource/tenant/audit/SDK regressions and reviewed upgrade/rollback. No parallel active issuers by accident. Not an Alpha prerequisite.
