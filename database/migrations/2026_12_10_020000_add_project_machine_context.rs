use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "CREATE TABLE project_machine_context (
        organization_id uuid NOT NULL,
        project_id uuid NOT NULL,
        device_id uuid NOT NULL,
        alias varchar(63) NOT NULL CHECK(alias ~ '^[a-z][a-z0-9-]{{0,62}}$'),
        machine_role varchar(63) NOT NULL CHECK(machine_role ~ '^[a-z][a-z0-9-]{{0,62}}$'),
        environment text NOT NULL CHECK(environment IN ('development','testing','staging','production','other')),
        description varchar(500) NOT NULL DEFAULT '',
        updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
        PRIMARY KEY(organization_id,project_id,device_id),
        UNIQUE(organization_id,project_id,alias),
        FOREIGN KEY(organization_id,project_id) REFERENCES projects(organization_id,id) ON DELETE CASCADE,
        FOREIGN KEY(organization_id,device_id) REFERENCES devices(organization_id,id) ON DELETE RESTRICT
    );
    CREATE INDEX workspace_bindings_project_device ON workspace_device_bindings(organization_id,project_id,device_id) WHERE state='pending';
    ALTER TABLE remote_job_intents ADD COLUMN project_target jsonb CHECK(project_target IS NULL OR (
        jsonb_typeof(project_target)='object'
        AND project_target->>'organization_id'=organization_id::text
        AND project_target->>'project_id'=project_id::text
        AND project_target->>'device_id'=device_id::text
        AND project_target->'workspace'->>'binding_id'=binding_id::text
    ) IS TRUE);
    CREATE FUNCTION roxi_preserve_project_target() RETURNS trigger LANGUAGE plpgsql
    SET search_path = pg_catalog, public AS $$ BEGIN
        IF NEW.project_target IS DISTINCT FROM OLD.project_target THEN
            RAISE EXCEPTION 'Accepted project target is immutable';
        END IF;
        RETURN NEW;
    END; $$;
    CREATE TRIGGER roxi_preserve_project_target BEFORE UPDATE OF project_target ON remote_job_intents
    FOR EACH ROW EXECUTE FUNCTION roxi_preserve_project_target();").unprepared().await?;
    Ok(())
}
