-- DBA only. Use the existing dedicated production DB, never the dev/test cluster.
-- Run psql with -v dbname=ACTUAL_PRODUCTION_DB -f this-file on port 5432.
\if :{?dbname}
\else
\echo 'Specify the existing dedicated production database with -v dbname=...'
\quit 2
\endif
\connect :dbname
SELECT 'CREATE ROLE roxi_web' WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname='roxi_web')
\gexec
\password roxi_web
ALTER ROLE roxi_web LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS CONNECTION LIMIT 16;
GRANT CONNECT ON DATABASE :dbname TO roxi_web;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO roxi_web;
-- The web, worker and scheduler share the application runtime role; schema owner runs migrations.
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO roxi_web;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO roxi_web;
REVOKE INSERT, UPDATE, DELETE ON TABLE migrations FROM roxi_web;
