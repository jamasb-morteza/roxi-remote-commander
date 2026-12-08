//! Browser-supplied GIS credentials must be signature-verified, unlike a token obtained directly
//! from the OAuth token endpoint. Use only Google's fixed JWKS endpoint and RS256.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use laravel::http::client;
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: String,
}

#[derive(Deserialize)]
struct KeySet {
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Key {
    kid: String,
    kty: String,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    n: String,
    e: String,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: String,
    azp: Option<String>,
    sub: String,
    email: String,
    email_verified: bool,
    hd: Option<String>,
    nonce: String,
    exp: i64,
    iat: i64,
}

pub struct VerifiedGoogleIdentity {
    pub subject: String,
    pub email: String,
    pub nonce: String,
}

pub fn random_nonce() -> laravel::Result<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new().fill(&mut bytes).map_err(|_| laravel::abort(500))?;
    Ok(hex::encode(bytes))
}

fn decode<T: serde::de::DeserializeOwned>(part: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}

fn claims_valid(c: &Claims, audience: &str, nonce: &str, now: i64) -> bool {
    let email = c.email.to_ascii_lowercase();
    let authoritative = email.ends_with("@gmail.com")
        || c.hd.as_ref().is_some_and(|hd| {
            !hd.is_empty()
                && email
                    .rsplit_once('@')
                    .is_some_and(|(_, domain)| domain.eq_ignore_ascii_case(hd))
        });
    matches!(c.iss.as_str(), "accounts.google.com" | "https://accounts.google.com")
        && c.aud == audience
        && c.azp.as_ref().is_none_or(|azp| azp == audience)
        && !c.sub.is_empty()
        && c.sub.len() <= 255
        && c.email.len() <= 254
        && c.email_verified
        && authoritative
        && c.nonce == nonce
        && c.exp > now
        && c.iat <= now.saturating_add(60)
        && c.iat >= now.saturating_sub(600)
        && c.exp >= c.iat
        && c.exp <= c.iat.saturating_add(7200)
}

fn verified_claims(
    token: &str,
    keys: &KeySet,
    audience: &str,
    nonce: &str,
    now: i64,
) -> Option<VerifiedGoogleIdentity> {
    if token.len() > 8192 {
        return None;
    }
    let parts: Vec<_> = token.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let header: Header = decode(parts[0])?;
    if header.alg != "RS256" || header.kid.is_empty() || header.kid.len() > 128 {
        return None;
    }
    let mut matches = keys.keys.iter().filter(|key| {
        key.kid == header.kid
            && key.kty == "RSA"
            && key.alg.as_deref() == Some("RS256")
            && key.usage.as_deref() == Some("sig")
    });
    let key = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let n = URL_SAFE_NO_PAD.decode(&key.n).ok()?;
    let e = URL_SAFE_NO_PAD.decode(&key.e).ok()?;
    let sig = URL_SAFE_NO_PAD.decode(parts[2]).ok()?;
    let signed = format!("{}.{}", parts[0], parts[1]);
    signature::RsaPublicKeyComponents { n: &n, e: &e }
        .verify(&signature::RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &sig)
        .ok()?;
    let claims: Claims = decode(parts[1])?;
    if !claims_valid(&claims, audience, nonce, now) {
        return None;
    }
    Some(VerifiedGoogleIdentity {
        subject: claims.sub,
        email: claims.email.to_ascii_lowercase(),
        nonce: claims.nonce,
    })
}

pub async fn verify(token: &str, audience: &str, nonce: &str) -> laravel::Result<VerifiedGoogleIdentity> {
    laravel::abort_if(token.len() > 8192 || token.split('.').count() != 3, 403)?;
    // Reject malformed or mismatched claims before making an external request; still verify signature below.
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let payload = token
        .split('.')
        .nth(1)
        .and_then(decode::<Claims>)
        .ok_or_else(|| laravel::abort(403))?;
    laravel::abort_unless(claims_valid(&payload, audience, nonce, now), 403)?;
    let keys: KeySet = client::get("https://www.googleapis.com/oauth2/v3/certs")
        .ensure_successful()
        .await
        .and_then(|response| response.json())
        .map_err(|_| laravel::abort(503))?;
    verified_claims(
        token,
        &keys,
        audience,
        nonce,
        time::OffsetDateTime::now_utc().unix_timestamp(),
    )
    .ok_or_else(|| laravel::abort(403).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Claims {
        Claims {
            iss: "https://accounts.google.com".into(),
            aud: "client".into(),
            azp: None,
            sub: "subject".into(),
            email: "pilot@gmail.com".into(),
            email_verified: true,
            hd: None,
            nonce: "nonce".into(),
            exp: 1100,
            iat: 900,
        }
    }
    #[test]
    fn claims_reject_wrong_audience_nonce_issuer_expiry_and_unverified_email() {
        assert!(claims_valid(&fixture(), "client", "nonce", 1000));
        assert!(!claims_valid(&fixture(), "other", "nonce", 1000));
        assert!(!claims_valid(&fixture(), "client", "other", 1000));
        assert!(!claims_valid(&fixture(), "client", "nonce", 1100));
        let mut c = fixture();
        c.iss = "https://evil.example".into();
        assert!(!claims_valid(&c, "client", "nonce", 1000));
        let mut c = fixture();
        c.email_verified = false;
        assert!(!claims_valid(&c, "client", "nonce", 1000));
        let mut c = fixture();
        c.email = "pilot@example.org".into();
        assert!(!claims_valid(&c, "client", "nonce", 1000));
        c.hd = Some("example.org".into());
        assert!(claims_valid(&c, "client", "nonce", 1000));
        c.hd = Some("other.org".into());
        assert!(!claims_valid(&c, "client", "nonce", 1000));
    }
    #[test]
    fn signed_fixture_is_verified_and_signature_tampering_is_rejected() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../../tests/fixtures/google-id-token.json")).unwrap();
        let keys: KeySet = serde_json::from_value(fixture["keys"].clone()).unwrap();
        let token = fixture["token"].as_str().unwrap();
        let identity = verified_claims(token, &keys, "client", "nonce", 1000).expect("valid RSA signature");
        assert_eq!(identity.subject, "subject");
        let (message, signature) = token.rsplit_once('.').unwrap();
        let mut signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
        signature[0] ^= 1;
        let tampered = format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature));
        assert!(verified_claims(&tampered, &keys, "client", "nonce", 1000).is_none());
    }

    #[test]
    fn unsigned_and_unknown_key_are_rejected() {
        let keys = KeySet { keys: vec![] };
        assert!(verified_claims("eyJhbGciOiJub25lIiwia2lkIjoiayJ9.e30.", &keys, "client", "nonce", 1000).is_none());
        assert!(
            verified_claims(
                "eyJhbGciOiJSUzI1NiIsImtpZCI6ImsifQ.e30.AA",
                &keys,
                "client",
                "nonce",
                1000
            )
            .is_none()
        );
    }
}
