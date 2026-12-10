-- DBA: after the request quota migration, on the existing production DB only.
\set ON_ERROR_STOP on
\if :{?dbname}
\else
\echo 'Specify the production database using -v dbname=roxi_remote_commander'
\quit 2
\endif
\connect :dbname
SELECT current_database()='roxi_remote_commander' AND current_setting('port')='5432' AS correct_db \gset
\if :correct_db
BEGIN;
SET LOCAL lock_timeout='3s';
SET LOCAL statement_timeout='15s';
GRANT SELECT, INSERT, UPDATE ON TABLE public.request_quota_policies TO roxi_commander_web;
GRANT EXECUTE ON FUNCTION public.roxi_request_quota_lock(uuid,bigint),
    public.roxi_request_quota_snapshot(uuid,bigint,timestamptz) TO roxi_commander_web;
COMMIT;
\else
\echo 'Unexpected database or port; no grants applied.'
\quit 2
\endif
