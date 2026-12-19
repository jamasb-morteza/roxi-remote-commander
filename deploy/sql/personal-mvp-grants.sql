-- Production DBA script for Personal MVP (Step 4).
-- Reconciles runtime PostgreSQL privileges for `roxi_commander_web` and `roxi_transport`
-- after running all core migrations + local_mcp_oauth_migrations on `roxi_remote_commander`.
\set ON_ERROR_STOP on

SELECT current_database() = 'roxi_remote_commander' AS correct_db \gset
\if :correct_db
\else
\echo 'Wrong database; expected roxi_remote_commander. Aborting.'
\quit 2
\endif

BEGIN;
SET LOCAL lock_timeout = '5s';
SET LOCAL statement_timeout = '30s';

-- 1. Application runtime role (`roxi_commander_web`): web, worker, scheduler, and local OAuth MCP
GRANT USAGE ON SCHEMA public TO roxi_commander_web;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO roxi_commander_web;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO roxi_commander_web;
REVOKE INSERT, UPDATE, DELETE ON TABLE public.migrations FROM roxi_commander_web;

DO $quota$
BEGIN
    IF to_regprocedure('public.roxi_request_quota_lock(uuid,bigint)') IS NOT NULL THEN
        GRANT EXECUTE ON FUNCTION public.roxi_request_quota_lock(uuid,bigint),
            public.roxi_request_quota_snapshot(uuid,bigint,timestamptz) TO roxi_commander_web;
    END IF;
END
$quota$;

-- Keep legacy test-only pilot credential tables locked down.
DO $legacy_pilot$
BEGIN
    IF to_regclass('public.mcp_pilot_credentials') IS NOT NULL THEN
        REVOKE ALL ON TABLE public.mcp_pilot_credentials FROM roxi_commander_web;
    END IF;
    IF to_regclass('public.mcp_oauth_bindings') IS NOT NULL THEN
        REVOKE ALL ON TABLE public.mcp_oauth_bindings FROM roxi_commander_web;
    END IF;
END
$legacy_pilot$;

-- 2. Managed transport role (`roxi_transport`): add explicit opt-in operational lane grants
--    (ListPending + managed read / mutation / process) using PG18 virtual lock guards.
DO $transport_locks$
DECLARE
    t text;
    rel regclass;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'users',
        'organization_memberships',
        'agent_profiles',
        'devices',
        'device_sessions',
        'device_credentials',
        'device_certificate_pins',
        'workspace_device_bindings',
        'workspace_grants',
        'project_memberships',
        'project_machine_context',
        'mcp_local_account_bindings',
        'oauth_grants',
        'api_tokens',
        'oauth_clients'
    ] LOOP
        rel := to_regclass(format('public.%I', t));
        IF rel IS NULL THEN
            RAISE EXCEPTION 'Expected table public.% is missing; run migrations first', t;
        END IF;
        IF NOT EXISTS (
            SELECT 1 FROM pg_attribute
            WHERE attrelid = rel AND attname = 'roxi_transport_lock_guard' AND NOT attisdropped
        ) THEN
            EXECUTE format(
                'ALTER TABLE public.%I ADD COLUMN roxi_transport_lock_guard boolean GENERATED ALWAYS AS (true) VIRTUAL',
                t
            );
        END IF;
        EXECUTE format('GRANT UPDATE (roxi_transport_lock_guard) ON TABLE public.%I TO roxi_transport', t);
    END LOOP;
END
$transport_locks$;

GRANT SELECT ON TABLE
    public.organizations,
    public.projects,
    public.workspaces,
    public.workspace_device_bindings,
    public.workspace_grants,
    public.project_memberships,
    public.project_machine_context,
    public.mcp_local_account_bindings,
    public.oauth_grants,
    public.api_tokens,
    public.oauth_clients,
    public.remote_job_intents
TO roxi_transport;

GRANT UPDATE (
    state,
    dispatch_id,
    claimed_at,
    lease_expires_at,
    receipt,
    receipt_digest,
    finished_at,
    managed_session_id,
    mutation_managed,
    mutation_commit_at,
    mutation_cancelled_failure_digest,
    process_managed,
    process_authorized_at,
    process_cancelled_failure_digest,
    process_observed_stdout,
    process_observed_stderr
) ON TABLE public.remote_job_intents TO roxi_transport;

GRANT INSERT (intent_id, event) ON TABLE public.remote_job_intent_events TO roxi_transport;

COMMIT;
