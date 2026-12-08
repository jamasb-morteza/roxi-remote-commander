use crate::domains::{
    devices::{dto::enrollment::ClaimEnrollment, services::enrollment_crypto as crypto},
    profiles::{
        dto::profile::{ManagedProfileIdentity, ProfileIdentity},
        models::profile::ApprovedProfileEnrollment,
    },
};
use laravel::{db, prelude::*};
use uuid::Uuid;
pub fn proof_message(enrollment_id: &str, installation_id: &str, secret: &str) -> String {
    format!("roxi-profile-enrollment-v1\n{enrollment_id}\n{installation_id}\n{secret}")
}
pub async fn execute(input: ClaimEnrollment) -> laravel::Result<ProfileIdentity> {
    Ok(claim(input, false).await?.binding)
}

pub async fn execute_managed(input: ClaimEnrollment) -> laravel::Result<ManagedProfileIdentity> {
    claim(input, true).await
}

async fn claim(input: ClaimEnrollment, managed: bool) -> laravel::Result<ManagedProfileIdentity> {
    let id = Uuid::parse_str(&input.enrollment_id)
        .map_err(|_| laravel::abort(404))?
        .to_string();
    let secret = crypto::normalize_hex(&input.claim_secret, 32)?;
    let digest = crypto::digest_hex(&secret);
    db::transaction(async |tx| {
  let row:ApprovedProfileEnrollment=db::query!(tx,"SELECT e.organization_id::text AS organization_id,e.approved_by AS user_id,e.reported_installation_id::text AS reported_installation_id,e.display_name,e.public_key,e.claimed_device_id::text AS claimed_device_id,e.certificate_request_id::text AS certificate_request_id,e.certificate_csr_digest FROM device_enrollments e JOIN organization_memberships m ON m.organization_id=e.organization_id AND m.user_id=e.approved_by JOIN users u ON u.id=m.user_id WHERE e.id=CAST({id} AS uuid) AND e.reported_installation_id IS NOT NULL AND e.claim_digest={digest} AND e.approved_at IS NOT NULL AND e.cancelled_at IS NULL AND ((e.consumed_at IS NULL AND e.expires_at>clock_timestamp()) OR ({managed} AND e.claimed_device_id IS NOT NULL AND e.consumed_at>clock_timestamp()-interval '24 hours')) AND u.email_verified_at IS NOT NULL FOR UPDATE OF e FOR SHARE OF m,u").select_one_as().await?.or_abort(404)?;
  laravel::abort_unless(managed == row.certificate_request_id.is_some(),404)?;
  crypto::verify(&row.public_key,&input.signature,&proof_message(&id,&row.reported_installation_id,&secret))?;
  let org=&row.organization_id;let reported=&row.reported_installation_id;
  if let Some(device)=row.claimed_device_id.as_ref() {
      #[derive(db::FromRow)]
      struct Receipt { profile_id: String, installation_id: String }
      let receipt:Receipt=db::query!(tx,"SELECT p.id::text AS profile_id,p.installation_id::text AS installation_id FROM devices d JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN agent_installations i ON i.id=p.installation_id AND i.organization_id=p.organization_id WHERE d.id=CAST({device} AS uuid) AND d.organization_id=CAST({org} AS uuid) AND d.public_key={row.public_key} AND p.user_id={row.user_id} AND i.reported_installation_id=CAST({reported} AS uuid) AND d.revoked_at IS NULL AND p.revoked_at IS NULL FOR SHARE OF d,p").select_one_as().await?.or_abort(404)?;
      return Ok(ManagedProfileIdentity{binding:ProfileIdentity{profile_id:receipt.profile_id,device_id:device.clone(),installation_id:receipt.installation_id},organization_id:org.clone()});
  }
  // Grouping is tenant-scoped and self-reported, never used for authorization.
  let installation_id=db::query!(tx,"INSERT INTO agent_installations(organization_id,reported_installation_id) VALUES(CAST({org} AS uuid),CAST({reported} AS uuid)) ON CONFLICT(organization_id,reported_installation_id) DO UPDATE SET reported_installation_id=EXCLUDED.reported_installation_id RETURNING id::text").scalar::<String>().await?.or_abort(500)?;
  let stale=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM agent_profiles p JOIN device_enrollments e ON e.id=CAST({id} AS uuid) WHERE p.organization_id=CAST({org} AS uuid) AND p.installation_id=CAST({installation_id} AS uuid) AND p.user_id={row.user_id} AND p.revoked_at>=e.approved_at)").scalar::<bool>().await?.unwrap_or(true);
  laravel::abort_if(stale,409)?;
  let profile_id=db::query!(tx,"INSERT INTO agent_profiles(organization_id,installation_id,user_id,display_name) VALUES(CAST({org} AS uuid),CAST({installation_id} AS uuid),{row.user_id},{row.display_name}) ON CONFLICT(organization_id,installation_id,user_id) WHERE revoked_at IS NULL DO NOTHING RETURNING id::text").scalar::<String>().await?.or_abort(409)?;
  let fp=crypto::fingerprint(&row.public_key)?;
  let device_id=db::query!(tx,"INSERT INTO devices(organization_id,display_name,public_key,public_key_fingerprint,profile_id) VALUES(CAST({org} AS uuid),{row.display_name},{row.public_key},{fp},CAST({profile_id} AS uuid)) ON CONFLICT(public_key) DO NOTHING RETURNING id::text").scalar::<String>().await?.or_abort(409)?;
  let receipt=managed.then_some(device_id.clone());
  let n=db::query!(tx,"UPDATE device_enrollments SET consumed_at=clock_timestamp(),claimed_device_id=CAST({receipt} AS uuid) WHERE id=CAST({id} AS uuid) AND consumed_at IS NULL AND expires_at>clock_timestamp()").update().await?;laravel::abort_unless(n==1,409)?;
  if managed {
      let request_id=row.certificate_request_id.as_ref().or_abort(500)?;
      let csr_digest=row.certificate_csr_digest.as_ref().or_abort(500)?;
      db::query!(tx,"INSERT INTO device_certificate_approvals(request_id,organization_id,device_id,approved_by,csr_digest,expires_at) VALUES(CAST({request_id} AS uuid),CAST({org} AS uuid),CAST({device_id} AS uuid),{row.user_id},{csr_digest},clock_timestamp()+interval '15 minutes')").insert().await?;
  }
  Ok(ManagedProfileIdentity{binding:ProfileIdentity{profile_id,device_id,installation_id},organization_id:org.clone()})
 }).await
}
