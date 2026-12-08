use crate::domains::{
    connections::{
        actions::certificate_pins,
        dto::issuance::{IssueRequest, IssuedCertificate},
        services::issuer::{NativeIssuer, RENEW_BEFORE_SECS},
    },
    devices::services::enrollment_crypto as crypto,
    projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};
#[derive(db::FromRow)]
struct Owner {
    public_key: String,
    user_id: i64,
}
#[derive(db::FromRow)]
struct Prior {
    csr_digest: String,
    previous_fingerprint: Option<String>,
    fingerprint: String,
    certificate_hex: String,
    certificate_chain: String,
    not_after: i64,
}
#[derive(db::FromRow)]
struct Active {
    fingerprint: String,
    not_after: Option<i64>,
}
fn validate(req: &IssueRequest) -> laravel::Result<()> {
    for v in [&req.request_id, &req.organization_id, &req.device_id] {
        validate_id(v)?;
        laravel::abort_unless(
            uuid::Uuid::parse_str(v).is_ok_and(|id| !id.is_nil() && id.to_string() == *v),
            422,
        )?;
    }
    if let Some(fp) = &req.previous_fingerprint {
        laravel::abort_unless(crypto::normalize_hex(fp, 32)? == *fp, 422)?;
    }
    req.csr_digest()?;
    Ok(())
}
async fn owner(tx: &mut db::AnyTransaction<'_>, req: &IssueRequest) -> laravel::Result<Owner> {
    let org = &req.organization_id;
    let device = &req.device_id;
    let owner:Owner=db::query!(tx,"SELECT d.public_key,p.user_id FROM devices d JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE d.id=CAST({device} AS uuid) AND d.organization_id=CAST({org} AS uuid) AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d FOR SHARE OF p,m,u").select_one_as().await?.or_abort(404)?;
    crypto::verify(&owner.public_key, &req.signature, &req.proof_message()?)?;
    Ok(owner)
}
async fn active(tx: &mut db::AnyTransaction<'_>, device: &str) -> laravel::Result<Option<Active>> {
    Ok(db::query!(tx,"SELECT fingerprint,not_after FROM device_certificate_pins WHERE device_id=CAST({device} AS uuid) AND revoked_at IS NULL").select_one_as().await?)
}
/// Human approval of the exact signed CSR request, not blanket permission to mint.
pub async fn approve(actor: u64, req: &IssueRequest) -> laravel::Result<()> {
    laravel::abort_unless(crate::config::managed_transport::enabled(), 404)?;
    validate(req)?;
    let org = &req.organization_id;
    let device = &req.device_id;
    let id = &req.request_id;
    let digest = req.csr_digest()?;
    let previous = &req.previous_fingerprint;
    db::transaction(async |tx|{
  let owner=owner(tx,req).await?;
  laravel::abort_unless(u64::try_from(owner.user_id).ok()==Some(actor),403)?;
  laravel::abort_unless(active(tx,device).await?.map(|p|p.fingerprint)==*previous,409)?;
  let count=db::query!(tx,"SELECT count(*) FROM device_certificate_approvals WHERE device_id=CAST({device} AS uuid) AND consumed_at IS NULL AND expires_at>clock_timestamp()").scalar::<i64>().await?.unwrap_or(0);
  laravel::abort_if(count>=4,429)?;
  let recent=db::query!(tx,"SELECT count(*) FROM device_certificate_approvals WHERE device_id=CAST({device} AS uuid) AND created_at>clock_timestamp()-interval '1 minute'").scalar::<i64>().await?.unwrap_or(0);
  laravel::abort_if(recent>=5,429)?;
  let n=db::query!(tx,"INSERT INTO device_certificate_approvals(request_id,organization_id,device_id,approved_by,csr_digest,previous_fingerprint,expires_at) VALUES(CAST({id} AS uuid),CAST({org} AS uuid),CAST({device} AS uuid),{actor},{digest},{previous},clock_timestamp()+interval '15 minutes') ON CONFLICT(request_id) DO UPDATE SET expires_at=clock_timestamp()+interval '15 minutes',approved_by=EXCLUDED.approved_by WHERE device_certificate_approvals.organization_id=EXCLUDED.organization_id AND device_certificate_approvals.device_id=EXCLUDED.device_id AND device_certificate_approvals.csr_digest=EXCLUDED.csr_digest AND device_certificate_approvals.previous_fingerprint IS NOT DISTINCT FROM EXCLUDED.previous_fingerprint AND device_certificate_approvals.consumed_at IS NULL AND device_certificate_approvals.expires_at<=clock_timestamp()").update().await?;
  laravel::abort_unless(n==1,409)?;Ok(())
 }).await
}
/// peer is derived ONLY from a validated TLS connection, never from HTTP JSON or headers.
pub(crate) async fn issue(
    issuer: &NativeIssuer,
    req: &IssueRequest,
    peer: Option<&str>,
) -> laravel::Result<IssuedCertificate> {
    laravel::abort_unless(crate::config::managed_transport::enabled(), 404)?;
    validate(req)?;
    let org = &req.organization_id;
    let device = &req.device_id;
    let id = &req.request_id;
    let digest = req.csr_digest()?;
    let previous = &req.previous_fingerprint;
    db::transaction(async |tx|{
  let owner=owner(tx,req).await?;
  let current=active(tx,device).await?;
  let now=db::query!(tx,"SELECT extract(epoch from clock_timestamp())::bigint").scalar::<i64>().await?.or_abort(500)?;
  let prior:Option<Prior>=db::query!(tx,"SELECT csr_digest,previous_fingerprint,fingerprint,certificate_hex,certificate_chain::text AS certificate_chain,not_after FROM device_certificate_issuances WHERE request_id=CAST({id} AS uuid) AND organization_id=CAST({org} AS uuid) AND device_id=CAST({device} AS uuid)").select_one_as().await?;
  if let Some(prior)=prior{
   laravel::abort_unless(prior.csr_digest==digest&&prior.previous_fingerprint==*previous&&current.as_ref().is_some_and(|p|p.fingerprint==prior.fingerprint&&p.not_after.is_some_and(|expiry|expiry>now))&&prior.not_after>now,409)?;
   // Public certificate only; exact authenticated replay recovers lost response even after old leaf revoked.
   return Ok(IssuedCertificate{request_id:id.clone(),fingerprint:prior.fingerprint,certificate_hex:prior.certificate_hex,chain_hex:serde_json::from_str(&prior.certificate_chain).map_err(|_|laravel::abort(500))?,not_after:prior.not_after})
  }
  laravel::abort_unless(current.as_ref().map(|p|p.fingerprint.clone())==*previous,409)?;
  let approved=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM device_certificate_approvals WHERE request_id=CAST({id} AS uuid) AND organization_id=CAST({org} AS uuid) AND device_id=CAST({device} AS uuid) AND approved_by={owner.user_id} AND csr_digest={digest} AND previous_fingerprint IS NOT DISTINCT FROM {previous} AND consumed_at IS NULL AND expires_at>clock_timestamp())").scalar::<bool>().await?.unwrap_or(false);
  let renewal=current.as_ref().is_some_and(|p|Some(p.fingerprint.as_str())==peer&&p.not_after.is_some_and(|expiry|expiry>now&&expiry-now<=RENEW_BEFORE_SECS));
  laravel::abort_unless(approved||renewal,403)?;
  let recent=db::query!(tx,"SELECT count(*) FROM device_certificate_issuances WHERE device_id=CAST({device} AS uuid) AND issued_at>clock_timestamp()-interval '1 hour'").scalar::<i64>().await?.unwrap_or(0);
  laravel::abort_if(recent>=3,429)?;
  let der=hex::decode(&req.csr_hex).map_err(|_|laravel::abort(422))?;
  let signed=issuer.sign(device,&der)?;let fp=certificate_pins::fingerprint(&signed.der)?;let cert=hex::encode(&signed.der);let expiry=signed.not_after;
  let chain=serde_json::to_string(&signed.chain_hex).map_err(|_|laravel::abort(500))?;
  let authorization=if approved{"approved"}else{"renewal"};
  db::query!(tx,"UPDATE device_certificate_pins SET revoked_at=clock_timestamp() WHERE device_id=CAST({device} AS uuid) AND revoked_at IS NULL").update().await?;
  db::query!(tx,"INSERT INTO device_certificate_pins(fingerprint,organization_id,device_id,not_after) VALUES({fp},CAST({org} AS uuid),CAST({device} AS uuid),{expiry})").insert().await?;
  let n=db::query!(tx,"INSERT INTO device_certificate_issuances(request_id,organization_id,device_id,csr_digest,previous_fingerprint,fingerprint,public_key_digest,certificate_hex,certificate_chain,not_after,issuance_reason) VALUES(CAST({id} AS uuid),CAST({org} AS uuid),CAST({device} AS uuid),{digest},{previous},{fp},{signed.public_key_digest},{cert},CAST({chain} AS jsonb),{expiry},{authorization}) ON CONFLICT DO NOTHING").update().await?;
  laravel::abort_unless(n==1,409)?;
  if approved{db::query!(tx,"UPDATE device_certificate_approvals SET consumed_at=clock_timestamp() WHERE request_id=CAST({id} AS uuid)").update().await?;}
  db::query!(tx,"UPDATE device_credentials SET revoked_at=clock_timestamp() WHERE device_id=CAST({device} AS uuid) AND revoked_at IS NULL").update().await?;
  db::query!(tx,"UPDATE device_auth_challenges SET consumed_at=clock_timestamp() WHERE device_id=CAST({device} AS uuid) AND consumed_at IS NULL").update().await?;
  db::query!(tx,"UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason='authorization_lost' WHERE device_id=CAST({device} AS uuid) AND closed_at IS NULL").update().await?;
  Ok(IssuedCertificate{request_id:id.clone(),fingerprint:fp,certificate_hex:cert,chain_hex:signed.chain_hex,not_after:expiry})
 }).await
}
