use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, r#"
        CREATE TABLE request_quota_policies (
            organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
            actor_id bigint NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
            request_limit bigint CHECK (request_limit BETWEEN 0 AND 1000000000),
            window_unit text NOT NULL DEFAULT 'day' CHECK (window_unit IN ('day','week','month')),
            updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
            PRIMARY KEY (organization_id, actor_id)
        );
        CREATE INDEX remote_job_intents_quota_usage
            ON remote_job_intents (organization_id, actor_id, created_at);
        CREATE FUNCTION roxi_request_quota_lock(p_org uuid, p_actor bigint)
        RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER SET search_path = pg_catalog, public AS $$
        BEGIN
            -- A fresh statement snapshot after the lock is essential because
            -- accepted intents, rather than a mutable counter, form the ledger.
            IF current_setting('transaction_isolation') <> 'read committed' THEN
                RAISE EXCEPTION 'Request quota requires READ COMMITTED isolation';
            END IF;
            INSERT INTO public.request_quota_policies(organization_id,actor_id)
                VALUES(p_org,p_actor) ON CONFLICT DO NOTHING;
            PERFORM actor_id FROM public.request_quota_policies
                WHERE organization_id=p_org AND actor_id=p_actor FOR UPDATE;
            RETURN FOUND;
        END
        $$;
        CREATE FUNCTION roxi_request_quota_snapshot(
            p_org uuid, p_actor bigint, p_at timestamptz
        ) RETURNS TABLE (
            request_limit bigint, window_unit text, used bigint, remaining bigint,
            window_start text, resets_at text, accepted_at text
        ) LANGUAGE sql STABLE SECURITY INVOKER SET search_path = pg_catalog, public AS $$
            WITH policy AS (
                SELECT q.request_limit, COALESCE(q.window_unit,'day') AS window_unit
                FROM (SELECT 1) AS singleton
                LEFT JOIN public.request_quota_policies q
                  ON q.organization_id=p_org AND q.actor_id=p_actor
            ), bounds AS (
                SELECT *, date_trunc(window_unit,p_at AT TIME ZONE 'UTC') AS utc_start FROM policy
            ), period AS (
                SELECT *, utc_start + CASE window_unit
                    WHEN 'day' THEN interval '1 day'
                    WHEN 'week' THEN interval '1 week'
                    ELSE interval '1 month' END AS utc_end FROM bounds
            ), counted AS (
                SELECT p.*, (SELECT count(*) FROM public.remote_job_intents j
                    WHERE j.organization_id=p_org AND j.actor_id=p_actor
                    AND j.created_at >= (p.utc_start AT TIME ZONE 'UTC')
                    AND j.created_at < (p.utc_end AT TIME ZONE 'UTC')) AS used
                FROM period p
            )
            SELECT request_limit, window_unit, used, CASE WHEN request_limit IS NULL THEN NULL
                ELSE greatest(request_limit-used,0) END,
                to_char(utc_start,'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                to_char(utc_end,'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                to_char(p_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
            FROM counted
        $$;
        REVOKE ALL ON FUNCTION roxi_request_quota_lock(uuid,bigint) FROM PUBLIC;
        REVOKE ALL ON FUNCTION roxi_request_quota_snapshot(uuid,bigint,timestamptz) FROM PUBLIC;
    "#).unprepared().await?;
    Ok(())
}
