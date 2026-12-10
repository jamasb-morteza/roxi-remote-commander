use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // Preserve the exact failed worker receipt digest when a Hub cancellation
    // wins before commit. The public cancelled job has no execution receipt.
    db::query!(tx, "ALTER TABLE remote_job_intents
        ADD COLUMN mutation_cancelled_failure_digest char(64),
        ADD CONSTRAINT mutation_cancelled_failure_check CHECK (
            mutation_cancelled_failure_digest IS NULL OR
            (mutation_managed AND state='cancelled' AND mutation_commit_at IS NULL
             AND cancel_requested_at IS NOT NULL AND receipt IS NULL AND receipt_digest IS NULL));
        CREATE FUNCTION roxi_preserve_mutation_cancelled_failure() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            IF OLD.mutation_cancelled_failure_digest IS NOT NULL AND
                NEW.mutation_cancelled_failure_digest IS DISTINCT FROM OLD.mutation_cancelled_failure_digest
            THEN RAISE EXCEPTION 'mutation cancellation receipt digest is immutable'; END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_mutation_cancelled_failure BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_mutation_cancelled_failure();").unprepared().await?;
    Ok(())
}
