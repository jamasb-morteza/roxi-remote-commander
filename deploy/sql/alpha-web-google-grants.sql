-- Execute only in the dedicated production database after the Google login migration.
\if :{?dbname}
\else
\echo 'Specify the production database using -v dbname=roxi_remote_commander'
\quit 2
\endif
\connect :dbname
SELECT current_database() = 'roxi_remote_commander' AS correct_db
\gset
\if :correct_db
BEGIN;
GRANT SELECT, INSERT, DELETE ON TABLE public.google_login_replays TO roxi_commander_web;
COMMIT;
\else
\echo 'Unexpected database; no grants applied.'
\quit 2
\endif
