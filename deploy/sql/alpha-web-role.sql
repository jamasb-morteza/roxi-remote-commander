-- DBA only. Use the existing dedicated production DB, never the dev/test cluster.
-- Run psql with -v dbname=ACTUAL_PRODUCTION_DB -f this-file on port 5432.
\if :{?dbname}
\else
\echo 'Specify the existing dedicated production database with -v dbname=...'
\quit 2
\endif
\connect :dbname
SELECT 'CREATE ROLE roxi_commander_web' WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname='roxi_commander_web')
\gexec
\password roxi_commander_web
ALTER ROLE roxi_commander_web LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 16;
GRANT CONNECT ON DATABASE :dbname TO roxi_commander_web;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO roxi_commander_web;
-- The web, worker and scheduler share the application runtime role; schema owner runs migrations.
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO roxi_commander_web;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO roxi_commander_web;
REVOKE INSERT, UPDATE, DELETE ON TABLE migrations FROM roxi_commander_web;
-- Existing deployments use request-quota-web-grants.sql after the migration.
-- Fresh role provisioning may happen before or after it.
DO $quota$
BEGIN
    IF to_regprocedure('public.roxi_request_quota_lock(uuid,bigint)') IS NOT NULL THEN
        GRANT EXECUTE ON FUNCTION public.roxi_request_quota_lock(uuid,bigint),
            public.roxi_request_quota_snapshot(uuid,bigint,timestamptz) TO roxi_commander_web;
    END IF;
END
$quota$;

-- Pilot identity tables must remain inaccessible to ordinary deployed roles
-- until the separate authenticated MCP rollout has been reviewed.
DO $mcp_identity$
BEGIN
    IF to_regclass('public.mcp_pilot_credentials') IS NOT NULL THEN
        REVOKE ALL ON TABLE public.mcp_pilot_credentials FROM roxi_commander_web;
    END IF;
    IF to_regclass('public.mcp_oauth_bindings') IS NOT NULL THEN
        REVOKE ALL ON TABLE public.mcp_oauth_bindings FROM roxi_commander_web;
    END IF;
END
$mcp_identity$;
