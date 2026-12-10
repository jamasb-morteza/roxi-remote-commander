-- DBA: after the project machine context migration; existing production database only.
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
GRANT SELECT, INSERT, UPDATE ON TABLE public.project_machine_context TO roxi_commander_web;
COMMIT;
\else
\echo 'Unexpected database or port; no grants applied.'
\quit 2
\endif
