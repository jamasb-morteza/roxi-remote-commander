use crate::{
    Error, Result,
    connections::{
        credentials::CredentialClient,
        tls::{issuer_recovery_tls, profile_tls},
    },
    profiles::Store,
};
use uuid::Uuid;
/// Run before every managed credential cycle. No automatic recovery issuance after
/// expiry: an explicit persisted request plus owner approval is required.
pub async fn ensure_certificate(store: &Store, id: Uuid) -> Result<bool> {
    let config = store.managed_config(id)?.ok_or(Error::Authentication)?;
    let status = store.tls_expiry(id)?;
    let pending = store.pending_managed(id)?;
    let request = match pending {
        Some(req) => req,
        None => match status {
            Some(s) if !s.expired && !s.renewal_due => return Ok(false),
            Some(s) if !s.expired => {
                profile_tls(store, id)?;
                store.prepare_managed(id)?
            }
            _ => return Err(Error::Authentication),
        },
    };
    // Expired or missing certificate can only use explicit approval or replay a committed receipt.
    // A malformed active key is not silently treated as a valid TLS identity.
    let tls = match profile_tls(store, id) {
        Ok(tls) => tls,
        Err(Error::Authentication) => issuer_recovery_tls(store, id)?,
        Err(e) => return Err(e),
    };
    let client = CredentialClient::new(&config.issuer_origin, (*tls).clone())?;
    let reply = client.issue_managed(store, id, &request).await?;
    store.finish_managed(id, &reply)?;
    Ok(true)
}
