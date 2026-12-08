use crate::domains::{
    credentials::{dto::credential::Credential, models::challenge::AuthChallenge},
    devices::services::enrollment_crypto as crypto,
    projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};
pub fn proof_message(id: &str, device: &str, nonce: &str) -> String {
    format!("roxi-device-access-v1\n{id}\n{device}\n{nonce}")
}
pub async fn execute(id: &str, signature: &str) -> laravel::Result<Credential> {
    validate_id(id)?;
    db::transaction(async |tx|{
  let c:AuthChallenge=db::query!(tx,"SELECT c.device_id::text AS device_id,d.organization_id::text AS organization_id,d.public_key,c.nonce FROM device_auth_challenges c JOIN devices d ON d.id=c.device_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.id=CAST({id} AS uuid) AND c.certificate_fingerprint IS NULL AND c.consumed_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d,c FOR SHARE OF m,u").select_one_as().await?.or_abort(401)?;
  crypto::verify(&c.public_key,signature,&proof_message(id,&c.device_id,&c.nonce))?;
  let device=&c.device_id;let org=&c.organization_id;
  let managed=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM device_certificate_pins WHERE device_id=CAST({device} AS uuid) AND not_after IS NOT NULL)").scalar::<bool>().await?.unwrap_or(true);
  laravel::abort_if(managed,401)?;
  let n=db::query!(tx,"UPDATE device_auth_challenges SET consumed_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND consumed_at IS NULL AND expires_at>clock_timestamp()").update().await?;
  laravel::abort_unless(n==1,401)?;
  let token=crypto::random_hex::<32>()?;let digest=crypto::digest_hex(&token);
  db::query!(tx,"UPDATE device_credentials SET revoked_at=clock_timestamp() WHERE device_id=CAST({device} AS uuid) AND revoked_at IS NULL").update().await?;
  db::query!(tx,"INSERT INTO device_credentials(organization_id,device_id,token_digest,expires_at) VALUES(CAST({org} AS uuid),CAST({device} AS uuid),{digest},clock_timestamp()+interval '5 minutes')").insert().await?;
  db::query!(tx,"UPDATE devices SET connection_generation=connection_generation+1 WHERE id=CAST({device} AS uuid)").update().await?;
  Ok(Credential{access_token:token,token_type:"Bearer",expires_in:300})
 }).await
}
