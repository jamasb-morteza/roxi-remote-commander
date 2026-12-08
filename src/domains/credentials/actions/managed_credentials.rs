//! Certificate-bound access. The caller must be the TLS listener, not a header or JSON parser.
use crate::domains::{
    credentials::dto::credential::{Challenge, Credential, DevicePrincipal},
    devices::services::enrollment_crypto as crypto,
    projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};

#[derive(db::FromRow)]
struct ManagedChallenge {
    device_id: String,
    organization_id: String,
    public_key: String,
    nonce: String,
    attempts: i16,
}

pub async fn challenge(device: &str, peer: &str) -> laravel::Result<Challenge> {
    validate_id(device)?;
    let nonce = crypto::random_hex::<32>()?;
    db::transaction(async |tx|{
        db::query!(tx,"SELECT d.id::text FROM devices d JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id JOIN device_certificate_pins pin ON pin.device_id=d.id AND pin.organization_id=d.organization_id WHERE d.id=CAST({device} AS uuid) AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL AND pin.fingerprint={peer} AND pin.revoked_at IS NULL AND pin.not_after>extract(epoch from clock_timestamp()) FOR UPDATE OF d FOR SHARE OF m,u").scalar::<String>().await?.or_abort(401)?;
        let count=db::query!(tx,"SELECT count(*) FROM device_auth_challenges WHERE device_id=CAST({device} AS uuid) AND consumed_at IS NULL AND expires_at>clock_timestamp()").scalar::<i64>().await?.unwrap_or(0);
        laravel::abort_if(count>=4,429)?;
        let recent=db::query!(tx,"SELECT count(*) FROM device_auth_challenges WHERE device_id=CAST({device} AS uuid) AND created_at>clock_timestamp()-interval '1 minute'").scalar::<i64>().await?.unwrap_or(0);
        laravel::abort_if(recent>=10,429)?;
        let id=db::query!(tx,"INSERT INTO device_auth_challenges(device_id,nonce,expires_at,certificate_fingerprint) VALUES(CAST({device} AS uuid),{nonce},clock_timestamp()+interval '60 seconds',{peer}) RETURNING id::text").scalar::<String>().await?.or_abort(500)?;
        Ok(Challenge{challenge_id:id,device_id:device.into(),nonce,expires_in:60})
    }).await
}
pub fn proof_message(id: &str, device: &str, nonce: &str, peer: &str) -> String {
    format!("roxi-device-access-mtls-v1\n{id}\n{device}\n{nonce}\n{peer}")
}
pub async fn exchange(id: &str, signature: &str, peer: &str) -> laravel::Result<Credential> {
    validate_id(id)?;
    let result = db::transaction(async |tx| -> laravel::Result<Option<Credential>> {
        let c: ManagedChallenge = db::query!(tx,"SELECT c.device_id::text AS device_id,d.organization_id::text AS organization_id,d.public_key,c.nonce,c.attempts FROM device_auth_challenges c JOIN devices d ON d.id=c.device_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.id=CAST({id} AS uuid) AND c.certificate_fingerprint={peer} AND c.consumed_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d,c FOR SHARE OF m,u").select_one_as().await?.or_abort(401)?;
        laravel::abort_unless(c.attempts < 5, 401)?;
        let device=&c.device_id;
        let org=&c.organization_id;
        let valid=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM device_certificate_pins WHERE device_id=CAST({device} AS uuid) AND fingerprint={peer} AND revoked_at IS NULL AND not_after>extract(epoch from clock_timestamp()))").scalar::<bool>().await?.unwrap_or(false);
        laravel::abort_unless(valid,401)?;
        if crypto::verify(&c.public_key,signature,&proof_message(id,device,&c.nonce,peer)).is_err() {
            db::query!(tx,"UPDATE device_auth_challenges SET attempts=attempts+1,consumed_at=CASE WHEN attempts+1>=5 THEN clock_timestamp() ELSE consumed_at END WHERE id=CAST({id} AS uuid) AND attempts<5 AND consumed_at IS NULL").update().await?;
            return Ok(None);
        }
        let n=db::query!(tx,"UPDATE device_auth_challenges SET attempts=attempts+1,consumed_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND attempts<5 AND consumed_at IS NULL").update().await?;
        laravel::abort_unless(n==1,401)?;
        let token=crypto::random_hex::<32>()?;
        let digest=crypto::digest_hex(&token);
        db::query!(tx,"UPDATE device_credentials SET revoked_at=clock_timestamp() WHERE device_id=CAST({device} AS uuid) AND revoked_at IS NULL").update().await?;
        db::query!(tx,"INSERT INTO device_credentials(organization_id,device_id,token_digest,expires_at,certificate_fingerprint) VALUES(CAST({org} AS uuid),CAST({device} AS uuid),{digest},clock_timestamp()+interval '5 minutes',{peer})").insert().await?;
        db::query!(tx,"UPDATE devices SET connection_generation=connection_generation+1 WHERE id=CAST({device} AS uuid)").update().await?;
        Ok(Some(Credential{access_token:token,token_type:"Bearer",expires_in:300}))
    }).await?;
    result.ok_or_else(|| laravel::abort(401))
}
pub(crate) async fn identity(token: &str, peer: &str) -> laravel::Result<DevicePrincipal> {
    let token = crypto::normalize_hex(token, 32).map_err(|_| laravel::abort(401))?;
    let digest = crypto::digest_hex(&token);
    db::query!("SELECT d.organization_id::text AS organization_id,p.id::text AS profile_id,d.id::text AS device_id,p.user_id,d.connection_generation AS generation FROM device_credentials c JOIN devices d ON d.id=c.device_id AND d.organization_id=c.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id JOIN device_certificate_pins pin ON pin.device_id=d.id AND pin.organization_id=d.organization_id AND pin.fingerprint=c.certificate_fingerprint WHERE c.token_digest={digest} AND c.certificate_fingerprint={peer} AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL AND pin.revoked_at IS NULL AND pin.not_after>extract(epoch from clock_timestamp())").select_one_as().await?.or_abort(401)
}
