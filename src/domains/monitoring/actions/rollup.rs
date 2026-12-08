use crate::domains::{
    monitoring::dto::observation::DeviceMetricRollup, organizations::actions::get_organization,
    projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};

pub async fn execute(actor: u64, org: &str, device_id: &str) -> laravel::Result<DeviceMetricRollup> {
    get_organization::execute(actor, org).await?;
    validate_id(device_id)?;
    let visible = db::query!(
        "SELECT d.id::text FROM devices d JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=d.organization_id AND m.user_id={actor} JOIN users a ON a.id=m.user_id WHERE d.id=CAST({device_id} AS uuid) AND d.organization_id=CAST({org} AS uuid) AND (p.user_id={actor} OR (m.role IN ('owner','admin') AND a.email_verified_at IS NOT NULL))",
    )
    .scalar::<String>()
    .await?
    .or_abort(404)?;
    db::query!(
        "SELECT count(*)::bigint AS sample_count, max((payload->>'memory_current_bytes')::bigint) AS max_memory_bytes, avg((payload->>'memory_current_bytes')::bigint)::double precision AS avg_memory_bytes, sum((payload->>'oom_kills')::bigint)::bigint AS total_oom_kills, max(observed_at_ms) AS latest_observed_at_ms FROM device_resource_samples WHERE device_id=CAST({visible} AS uuid) AND organization_id=CAST({org} AS uuid) AND received_at>=clock_timestamp()-interval '24 hours'",
    )
    .select_one_as()
    .await?
    .or_abort(404)
}
