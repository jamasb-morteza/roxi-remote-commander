use crate::domains::projects::policies::project::validate_id;
use laravel::{db, prelude::*};

pub async fn execute(actor: u64, org: &str, project: &str) -> laravel::Result<()> {
    validate_id(org)?;
    validate_id(project)?;
    db::transaction(async |tx| {
        db::query!(
            tx,
            "SELECT m.user_id FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL FOR UPDATE OF m FOR SHARE OF u"
        )
        .scalar::<i64>()
        .await?
        .or_abort(404)?;

        let intent_states: Vec<String> = db::query!(
            tx,
            "SELECT state FROM remote_job_intents WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) FOR UPDATE"
        )
        .select_as::<String>()
        .await?;
        if intent_states
            .iter()
            .any(|state| matches!(state.as_str(), "pending_approval" | "claimed"))
        {
            return Err(laravel::abort_with(409, "active_jobs_in_progress"));
        }

        if !intent_states.is_empty() {
            db::query!(
                tx,
                "DELETE FROM remote_job_intent_events WHERE intent_id IN (SELECT id FROM remote_job_intents WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid))"
            )
            .update()
            .await?;
            db::query!(
                tx,
                "DELETE FROM remote_job_intents WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid)"
            )
            .update()
            .await?;
        }

        let deleted = db::query!(
            tx,
            "DELETE FROM projects WHERE organization_id=CAST({org} AS uuid) AND id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        laravel::abort_unless(deleted == 1, 404)?;
        Ok(())
    })
    .await
}
