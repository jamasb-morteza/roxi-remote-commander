//! Session identity is supplied only by the mTLS gateway after authentication.
use crate::domains::{
    connections::dto::session::SessionIdentity,
    credentials::dto::credential::DevicePrincipal,
    jobs::{
        actions::read_lease,
        dto::{
            managed_read::{Command, Outcome},
            read_lease::CompleteRead,
        },
    },
};
use laravel::{db, prelude::*};

pub(crate) async fn execute(s: &SessionIdentity, peer: &str, command: Command) -> laravel::Result<Outcome> {
    let job = command.job();
    laravel::abort_if(job.is_nil(), 422)?;
    let id = job.to_string();
    db::transaction(async |tx| {
        let p = lock_session(tx, s, peer).await?;
        let session = &s.session_id;
        let result: laravel::Result<Outcome> = match command {
            Command::Offer { .. } => Ok(Outcome::Offer(read_lease::managed_offer_locked(tx, &p, &id).await?)),
            Command::Claim { signature, .. } => Ok(Outcome::Lease(
                read_lease::managed_claim_locked(tx, &p, &id, &signature, session).await?,
            )),
            Command::Check { dispatch_id, .. } => {
                let cancel = read_lease::managed_check_locked(tx, &p, &id, &dispatch_id.to_string(), session).await?;
                Ok(if cancel {
                    Outcome::CancelRequested
                } else {
                    Outcome::Current
                })
            }
            Command::CancelAck { dispatch_id, .. } => Ok(Outcome::Completion(
                read_lease::managed_cancel_locked(tx, &p, &id, &dispatch_id.to_string()).await?,
            )),
            Command::Complete {
                dispatch_id, receipt, ..
            } => Ok(Outcome::Completion(
                read_lease::managed_complete_locked(tx, &p, &id, CompleteRead { dispatch_id, receipt }).await?,
            )),
        };
        let result = result?;
        #[cfg(feature = "qa-restricted-runtime")]
        match &result {
            Outcome::Lease(_) => {
                crate::domains::jobs::services::authority::qa_pause_at_crash_boundary("read_claim_uncommitted", &id)
            }
            Outcome::Completion(c) if c.state == "succeeded" && !c.duplicate => {
                crate::domains::jobs::services::authority::qa_pause_at_crash_boundary(
                    "read_completion_uncommitted",
                    &id,
                )
            }
            _ => {}
        }
        Ok(result)
    })
    .await
}

/// Shared live session/credential fence for the explicitly negotiated lanes.
pub(super) async fn lock_session(
    tx: &mut db::Transaction<'_>,
    s: &SessionIdentity,
    peer: &str,
) -> laravel::Result<DevicePrincipal> {
    let device = &s.device_id;
    let org = &s.organization_id;
    let profile = &s.profile_id;
    let session = &s.session_id;
    let generation = s.generation;
    // Serialize with credential rotation, certificate revocation and session replacement.
    db::query!(tx,"SELECT id::text FROM devices WHERE id=CAST({device} AS uuid) AND organization_id=CAST({org} AS uuid) AND profile_id=CAST({profile} AS uuid) AND connection_generation={generation} AND revoked_at IS NULL FOR UPDATE").scalar::<String>().await?.or_abort(401)?;
    let p:DevicePrincipal=db::query!(tx,"SELECT d.organization_id::text AS organization_id,p.id::text AS profile_id,d.id::text AS device_id,p.user_id,d.connection_generation AS generation FROM device_sessions s JOIN devices d ON d.id=s.device_id AND d.organization_id=s.organization_id JOIN device_credentials c ON c.id=s.credential_id AND c.device_id=d.id AND c.organization_id=d.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id JOIN device_certificate_pins pin ON pin.device_id=d.id AND pin.organization_id=d.organization_id AND pin.fingerprint=s.certificate_fingerprint WHERE s.id=CAST({session} AS uuid) AND s.device_id=CAST({device} AS uuid) AND s.organization_id=CAST({org} AS uuid) AND s.generation={generation} AND s.generation=d.connection_generation AND s.closed_at IS NULL AND s.last_seen_at>clock_timestamp()-interval '60 seconds' AND s.certificate_fingerprint={peer} AND c.certificate_fingerprint={peer} AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND pin.revoked_at IS NULL AND pin.not_after>extract(epoch from clock_timestamp()) AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR SHARE OF s,c,p,m,u,pin").select_one_as().await?.or_abort(401)?;
    Ok(p)
}
