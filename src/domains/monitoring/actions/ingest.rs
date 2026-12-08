use crate::domains::{
    devices::services::enrollment_crypto as crypto,
    monitoring::dto::observation::{Accepted, Batch},
};
use laravel::{db, prelude::*};
use std::collections::BTreeSet;
/// Agent-reported cgroup counters only. Never use these values to grant authority or reserve worker capacity.
pub async fn execute(token: &str, batch: Batch) -> laravel::Result<Accepted> {
    let token = crypto::normalize_hex(token, 32).map_err(|_| laravel::abort(401))?;
    let digest = crypto::digest_hex(&token);
    laravel::abort_if(batch.samples.is_empty() || batch.samples.len() > 32, 422)?;
    let mut seen = BTreeSet::new();
    for s in &batch.samples {
        s.validate()?;
        laravel::abort_unless(seen.insert(s.sample_id), 422)?;
    }
    db::transaction(async |tx|{
  let device=db::query!(tx,"SELECT d.id::text FROM device_credentials c JOIN devices d ON d.id=c.device_id AND d.organization_id=c.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.token_digest={digest} AND c.certificate_fingerprint IS NULL AND NOT EXISTS(SELECT 1 FROM device_certificate_pins pin WHERE pin.device_id=d.id AND pin.not_after IS NOT NULL) AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d FOR SHARE OF m,u").scalar::<String>().await?.or_abort(401)?;
  let org=db::query!(tx,"SELECT organization_id::text FROM device_credentials WHERE device_id=CAST({device} AS uuid) AND token_digest={digest} AND revoked_at IS NULL AND expires_at>clock_timestamp()").scalar::<String>().await?.or_abort(401)?;
  let now=db::query!(tx,"SELECT (extract(epoch from clock_timestamp())*1000)::bigint").scalar::<i64>().await?.or_abort(500)?;
  let mut result=Accepted{inserted:0,duplicates:0};
  for sample in batch.samples{
   laravel::abort_if(sample.observed_at_ms<now-7*86400000||sample.observed_at_ms>now+300000,422)?;
   let id=sample.sample_id.to_string();let stamp=sample.observed_at_ms;
   let body=serde_json::to_string(&sample).map_err(|_|laravel::abort(422))?;
   let n=db::query!(tx,"INSERT INTO device_resource_samples(organization_id,device_id,sample_id,observed_at_ms,payload) VALUES(CAST({org} AS uuid),CAST({device} AS uuid),CAST({id} AS uuid),{stamp},CAST({body} AS jsonb)) ON CONFLICT(device_id,sample_id) DO NOTHING").update().await?;
   if n==1{result.inserted+=1;}else{
    let same=db::query!(tx,"SELECT payload=CAST({body} AS jsonb) FROM device_resource_samples WHERE device_id=CAST({device} AS uuid) AND sample_id=CAST({id} AS uuid)").scalar::<bool>().await?.unwrap_or(false);
    laravel::abort_unless(same,409)?;result.duplicates+=1;
   }
  }
  db::query!(tx,"DELETE FROM device_resource_samples WHERE device_id=CAST({device} AS uuid) AND (received_at<clock_timestamp()-interval '7 days' OR sample_id IN (SELECT sample_id FROM device_resource_samples WHERE device_id=CAST({device} AS uuid) ORDER BY received_at DESC,sample_id DESC OFFSET 1000))").delete().await?;
  Ok(result)
 }).await
}
