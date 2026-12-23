//! The stored token.

use laravel::db::{self, Json};
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::ability::EVERY_ABILITY;
use crate::events::{RevokedToken, TokensRevoked};
use crate::{Ability, HasApiTokens};

/// A personal API token, acting as its holder within its abilities until it expires or is revoked.
///
/// Only a SHA-256 hash of its secret is kept: the secret is random and long, so a slow hash would only slow down
/// every request, and a leaked table opens nothing.
#[model]
pub struct ApiToken {
    /// Its key, part of the token so that it is found without searching by the secret.
    pub id: i64,
    /// What kind of holder it acts as, such as [`USER`](crate::USER).
    pub holder_type: String,
    /// Whom it acts as, among holders of that kind.
    pub holder_id: i64,
    /// What its holder calls it, such as "iPhone".
    pub name: String,
    #[serde(skip)]
    secret_hash: SecretHash,
    /// Whether it was issued without a checksum, such as by an application before it used this package. Only such a
    /// token may come without one, and only while the application accepts them.
    #[serde(skip)]
    issued_without_checksum: bool,
    /// The names of what it may be used for, such as `posts:read`; `*` for everything. As stored, except on the token
    /// a request came with, which has only those its holder may still give. Ask [`can`](Self::can) rather than
    /// reading them.
    pub abilities: Json<Vec<String>>,
    /// When it stops working. Every token has one.
    pub expires_at: Timestamp,
    /// The one resource it opens, such as `https://example.com/mcp`, when an authorization server bound it to one
    /// (RFC 8707); `None` for a token that opens every route of the application its abilities allow.
    pub resource: Option<String>,
    /// When a client last used it, noted at most once a minute.
    pub last_used_at: Option<Timestamp>,
    /// When it was issued.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

impl ApiToken {
    /// Whether the token may be used for `ability`, such as `token.can(WRITE_POSTS)`.
    #[must_use]
    pub fn can(&self, ability: Ability) -> bool {
        self.abilities
            .0
            .iter()
            .any(|held| held == ability.name() || held == EVERY_ABILITY)
    }

    /// Whether the token may not be used for `ability`.
    #[must_use]
    pub fn cant(&self, ability: Ability) -> bool {
        !self.can(ability)
    }

    /// Whether the token may do everything, also what the application declares later.
    #[must_use]
    pub fn has_every_ability(&self) -> bool {
        self.abilities.0.iter().any(|held| held == EVERY_ABILITY)
    }

    /// The working token `plain_text` is, as a client presents it, such as to revoke it (RFC 7009); none when it is
    /// misshapen, wrong, expired or revoked. Unlike the guard it doesn't ask after the token's holder, count failed
    /// attempts or note the token as used: limit how often it may be asked where it is.
    ///
    /// ```ignore
    /// if let Some(token) = ApiToken::find_token(&form.token).await? {
    ///     token.revoke().await?;
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// When the token can't be read.
    pub async fn find_token(plain_text: &str) -> laravel::Result<Option<Self>> {
        let settings = laravel::resolve::<crate::settings::Settings>().await?;
        let Some(presented) = crate::plain::parse(plain_text, settings.without_checksum) else {
            return Ok(None);
        };
        let Some(token) = ApiToken::query().find(presented.id).await? else {
            return Ok(None);
        };
        let works = token.has_secret(presented.secret)
            && (presented.has_checksum || token.may_come_without_checksum())
            && !token.is_expired();

        Ok(works.then_some(token))
    }

    /// Whether its time ran out.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at.is_past()
    }

    /// Whether `holder` holds it.
    #[must_use]
    pub fn is_held_by<H: HasApiTokens>(&self, holder: &H) -> bool {
        self.holder_type == holder.holder_kind()
            && H::Key::try_from(self.holder_id).is_ok_and(|key| key == holder.token_holder_id())
    }

    /// Revokes the token: it stops working at once, and its row is gone. Deleted as a model, so that listeners of
    /// [`Deleted<ApiToken>`](laravel::model::Deleted) hear of it, and told as [`TokensRevoked`] in the same transaction.
    ///
    /// # Errors
    ///
    /// When it can't be deleted, or a listener of the event in the transaction fails.
    pub async fn revoke(self) -> laravel::Result<()> {
        db::transaction(async |_| {
            let Some(token) = ApiToken::query()
                .filter(ApiToken::id.eq(self.id))
                .lock_for_update()
                .first()
                .await?
            else {
                return Ok(());
            };
            let revoked = TokensRevoked {
                holder_type: token.holder_type.clone(),
                holder_id: token.holder_id,
                tokens: vec![RevokedToken {
                    id: token.id,
                    name: token.name.clone(),
                    resource: token.resource.clone(),
                }],
            };
            token.delete().await?;

            revoked.dispatch().await
        })
        .await
    }

    /// The tokens of the holder of `kind` with key `id`, newest first.
    pub(crate) async fn held_by(kind: &str, id: i64) -> laravel::Result<Vec<Self>> {
        ApiToken::query()
            .filter(ApiToken::holder_type.eq(kind))
            .filter(ApiToken::holder_id.eq(id))
            .order_by(ApiToken::id.desc())
            .get()
            .await
    }

    /// The token stored under `id`, read once per request however often it is asked for.
    pub(crate) async fn find_once(id: i64) -> laravel::Result<Option<Self>> {
        laravel::once_for(id, async |id| ApiToken::query().find(id).await).await
    }

    /// Whether a client may send it without its checksum: only when it was issued without one.
    pub(crate) fn may_come_without_checksum(&self) -> bool {
        self.issued_without_checksum
    }

    /// Whether `secret` is this token's. How long the answer takes doesn't tell how much of a guess was right.
    pub(crate) fn has_secret(&self, secret: &str) -> bool {
        self.secret_hash.0.as_bytes().ct_eq(hash(secret).0.as_bytes()).into()
    }

    /// Notes that a client used the token, at most once a minute, so that reading doesn't write on every request.
    pub(crate) async fn mark_used(&self) -> laravel::Result<()> {
        let now = laravel::now();
        let recently = now.minus(1.minutes()).timestamp();
        if self.last_used_at.is_some_and(|used| used >= recently) {
            return Ok(());
        }

        // Another request may have noted it since this one read the token...
        ApiToken::query()
            .filter(ApiToken::id.eq(self.id))
            .filter(ApiToken::last_used_at.is_null() | ApiToken::last_used_at.lt(recently))
            .update()
            .last_used_at(now.timestamp())
            .await?;

        Ok(())
    }
}

/// The stored SHA-256 of a token's secret. Its debug output is `SecretHash([redacted])`, so a token in a log line
/// shows no hash, as the framework's `PasswordHash` and `RememberToken` do.
#[derive(Clone, PartialEq, Eq, Newtype)]
pub struct SecretHash(String);

impl std::fmt::Debug for SecretHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretHash([redacted])")
    }
}

/// How a secret is stored: SHA-256, in lowercase hex.
pub(crate) fn hash(secret: &str) -> SecretHash {
    SecretHash(hex::encode(Sha256::digest(secret)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_stored_as_sha256_in_hex() {
        assert_eq!(
            hash("abc").0,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(format!("{:?}", hash("abc")), "SecretHash([redacted])");
    }
}
