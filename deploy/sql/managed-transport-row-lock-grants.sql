-- DBA-only deployment metadata for PostgreSQL 18+.
-- Do not grant UPDATE on authentication, membership or profile authority columns.
-- PostgreSQL row locking requires UPDATE privilege on at least one column.
-- A constant VIRTUAL generated column supplies only that privilege; it cannot
-- be set to an arbitrary value and needs no heap rewrite. No data backfill.
\set ON_ERROR_STOP on
\if :{?dbname}
\else
\set dbname roxi_remote_commander
\endif
SELECT current_database() = :'dbname' AS correct_db \gset
\if :correct_db
\else
\echo 'Wrong database; no changes made.'
\quit 2
\endif
BEGIN;
SET LOCAL lock_timeout = '3s';
SET LOCAL statement_timeout = '20s';
DO $guard$
DECLARE
    t text;
    rel regclass;
    generated_ok boolean;
BEGIN
    IF current_setting('server_version_num')::integer < 180000 THEN
        RAISE EXCEPTION 'PostgreSQL 18 or newer is required for virtual generated guards';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_roles WHERE rolname='roxi_transport'
        AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb
        AND NOT rolbypassrls AND NOT rolinherit
    ) THEN
        RAISE EXCEPTION 'Expected restricted transport role; inspect role configuration';
    END IF;
    FOREACH t IN ARRAY ARRAY['users','organization_memberships','agent_profiles'] LOOP
        rel := to_regclass(format('public.%I',t));
        IF rel IS NULL OR NOT has_table_privilege('roxi_transport',rel,'SELECT') THEN
            RAISE EXCEPTION 'Expected transport SELECT privilege on %',t;
        END IF;
        IF EXISTS (
            SELECT 1 FROM pg_attribute a
            WHERE a.attrelid=rel AND a.attnum>0 AND NOT a.attisdropped
            AND a.attname<>'roxi_transport_lock_guard'
            AND has_column_privilege('roxi_transport',rel,a.attnum,'UPDATE')
        ) THEN
            RAISE EXCEPTION 'Unexpected existing authority-column UPDATE privilege on %; review manually',t;
        END IF;
        IF NOT EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid=rel AND a.attname='roxi_transport_lock_guard' AND NOT a.attisdropped) THEN
            EXECUTE format('ALTER TABLE public.%I ADD COLUMN roxi_transport_lock_guard boolean GENERATED ALWAYS AS (true) VIRTUAL',t);
        END IF;
        SELECT a.attgenerated='v' AND a.atttypid='boolean'::regtype
            AND pg_get_expr(d.adbin,d.adrelid)='true'
            INTO generated_ok
        FROM pg_attribute a JOIN pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
        WHERE a.attrelid=rel AND a.attname='roxi_transport_lock_guard' AND NOT a.attisdropped;
        IF generated_ok IS DISTINCT FROM true THEN
            RAISE EXCEPTION 'Unsafe existing guard on %',t;
        END IF;
        EXECUTE format('GRANT UPDATE (roxi_transport_lock_guard) ON TABLE public.%I TO roxi_transport',t);
    END LOOP;
END
$guard$;
SET LOCAL ROLE roxi_transport;
-- Verify exactly the lock classes used by issuer/session authentication.
SELECT 1 FROM public.users WHERE false FOR SHARE;
SELECT 1 FROM public.organization_memberships WHERE false FOR SHARE;
SELECT 1 FROM public.agent_profiles WHERE false FOR SHARE;
RESET ROLE;
COMMIT;
\echo 'Transport row-lock permissions verified; no identity or membership UPDATE granted.'
