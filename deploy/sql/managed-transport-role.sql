-- Run as a PostgreSQL DBA. Runtime-only role for the native certificate transport.
\if :{?dbname}
\else
\set dbname roxi_remote_commander
\endif

SELECT 'CREATE ROLE roxi_transport' WHERE NOT EXISTS (
    SELECT 1 FROM pg_roles WHERE rolname = 'roxi_transport'
)
\gexec

\password roxi_transport
ALTER ROLE roxi_transport LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT CONNECTION LIMIT 8;
GRANT CONNECT ON DATABASE :dbname TO roxi_transport;
\connect :dbname
GRANT USAGE ON SCHEMA public TO roxi_transport;

GRANT SELECT ON TABLE users,organization_memberships,agent_profiles,devices,
    device_certificate_pins,device_certificate_approvals,device_certificate_issuances,
    device_auth_challenges,device_credentials,device_sessions TO roxi_transport;
GRANT INSERT ON TABLE device_certificate_pins,device_certificate_issuances,
    device_auth_challenges,device_credentials,device_sessions TO roxi_transport;
GRANT UPDATE ON TABLE devices,device_certificate_pins,device_certificate_approvals,
    device_auth_challenges,device_credentials,device_sessions TO roxi_transport;

-- Intentionally absent: DELETE, DDL, migrations, jobs/queues, revocation audit,
-- remote execution and filesystem access.

-- PostgreSQL 18: grant row-lock capability without authority-column writes.
\ir managed-transport-row-lock-grants.sql
