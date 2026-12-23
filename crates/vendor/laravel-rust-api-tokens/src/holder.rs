//! Whoever holds tokens: the application's users, and perhaps service accounts.

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, col};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::events::{RevokedToken, TokenHolderDeleted, TokensRevoked};
use crate::{Ability, ApiToken, PendingToken};

/// The kind of holder every application has: its users.
pub const USER: &str = "user";

/// Whoever holds API tokens. Implement it on the application's `User`, and on any other kind of holder, such as a
/// service account, with a [kind](HasApiTokens::holder_kind) of its own.
///
/// ```ignore
/// impl HasApiTokens for User {
///     type Key = u64;
///
///     async fn find_token_holder(kind: &str, id: u64) -> laravel::Result<Option<Self>> {
///         if kind != laravel_rust_api_tokens::USER {
///             return Ok(None);
///         }
///         User::query().find(id).await
///     }
///
///     fn token_holder_id(&self) -> u64 {
///         self.id
///     }
///
///     async fn may_use_tokens(&self) -> laravel::Result<bool> {
///         Ok(self.is_active)
///     }
///
///     async fn may_grant(&self, ability: &Ability) -> laravel::Result<bool> {
///         self.has_permission(ability.name()).await
///     }
/// }
/// ```
///
/// Whether the tokens work and what they may do are always the application's answers: a holder without
/// [`may_use_tokens`](HasApiTokens::may_use_tokens) and [`may_grant`](HasApiTokens::may_grant) doesn't compile.
///
/// ```
/// use laravel_rust_api_tokens::{Ability, HasApiTokens};
///
/// struct Robot;
///
/// impl HasApiTokens for Robot {
///     type Key = i64;
///
///     async fn find_token_holder(_kind: &str, _id: i64) -> laravel::Result<Option<Self>> {
///         Ok(None)
///     }
///
///     fn token_holder_id(&self) -> i64 {
///         1
///     }
///
///     async fn may_use_tokens(&self) -> laravel::Result<bool> {
///         Ok(true)
///     }
///
///     async fn may_grant(&self, _ability: &Ability) -> laravel::Result<bool> {
///         Ok(false)
///     }
/// }
/// ```
///
/// ```compile_fail,E0046
/// use laravel_rust_api_tokens::HasApiTokens;
///
/// struct Robot;
///
/// impl HasApiTokens for Robot {
///     type Key = i64;
///
///     async fn find_token_holder(_kind: &str, _id: i64) -> laravel::Result<Option<Self>> {
///         Ok(None)
///     }
///
///     fn token_holder_id(&self) -> i64 {
///         1
///     }
///
///     async fn may_use_tokens(&self) -> laravel::Result<bool> {
///         Ok(true)
///     }
/// }
/// ```
///
/// ```compile_fail,E0046
/// use laravel_rust_api_tokens::{Ability, HasApiTokens};
///
/// struct Robot;
///
/// impl HasApiTokens for Robot {
///     type Key = i64;
///
///     async fn find_token_holder(_kind: &str, _id: i64) -> laravel::Result<Option<Self>> {
///         Ok(None)
///     }
///
///     fn token_holder_id(&self) -> i64 {
///         1
///     }
///
///     async fn may_grant(&self, _ability: &Ability) -> laravel::Result<bool> {
///         Ok(false)
///     }
/// }
/// ```
///
/// Tokens keep their holder's kind and key, not a foreign key, so nothing deletes them along with a holder: where a
/// holder is deleted, call [`forget_token_holder`](HasApiTokens::forget_token_holder) in the same transaction. It
/// revokes the tokens and tells the packages built on them, such as OAuth, to remove what they keep for the holder.
pub trait HasApiTokens: Send + Sync + Sized + 'static {
    /// The type of its key: `u64` in an application from `laravel new --rust`, `i64` where the models say so. Tokens
    /// store it as a signed 64-bit `holder_id`; a key that doesn't fit there can't hold a token.
    type Key: Copy + PartialEq + Send + Sync + TryFrom<i64> + TryInto<i64>;

    /// The holder stored as `kind` under `id`, if there still is one. `None` for a kind that isn't this type's.
    fn find_token_holder(kind: &str, id: Self::Key) -> impl Future<Output = laravel::Result<Option<Self>>> + Send;

    /// What kind of holder this is, stored with its tokens: [`USER`] unless the application has more than one kind,
    /// such as an enum of users and service accounts that answers per holder. At most 32 characters, the length of
    /// the column. It is the only place the kind is decided.
    fn holder_kind(&self) -> &'static str {
        USER
    }

    /// Its key among holders of its kind, such as `users.id`.
    fn token_holder_id(&self) -> Self::Key;

    /// Whether the holder's tokens work right now, such as while the account is active. Asked on every request, so
    /// they stop working the moment it no longer holds. The application always answers it: there is no default, so
    /// a deactivated account's tokens can't go on working because nobody thought of it.
    fn may_use_tokens(&self) -> impl Future<Output = laravel::Result<bool>> + Send;

    /// Whether the holder may give a token `ability`, such as when they hold the permission it stands for. Asked when
    /// a token is issued and on every request it makes, once for each of its abilities: a token keeps only those its
    /// holder may still give, so a token never does more than its holder may now. Keep it cheap, and don't remember
    /// it across requests, or a right taken away lives on.
    ///
    /// The application always answers it: there is no default, so no holder can give `*` because nobody thought of
    /// it. An application without a reason to hold anything back answers yes, and says so in its own code.
    fn may_grant(&self, ability: &Ability) -> impl Future<Output = laravel::Result<bool>> + Send;

    /// Which of `abilities` the holder may give a token, in their order. Asks [`may_grant`](Self::may_grant) for
    /// each, unless the application answers them together, such as from the holder's permissions loaded once. Asked
    /// on every request a token makes, for the token's abilities, and when a token is issued.
    fn grantable(&self, abilities: Vec<Ability>) -> impl Future<Output = laravel::Result<Vec<Ability>>> + Send {
        async move {
            let mut given = Vec::with_capacity(abilities.len());
            for ability in abilities {
                if self.may_grant(&ability).await? {
                    given.push(ability);
                }
            }

            Ok(given)
        }
    }

    /// A new token named `name`, such as "iPhone", issued when awaited.
    ///
    /// ```ignore
    /// let issued = user.create_token("iPhone").abilities([READ_POSTS]).expires_in_days(30).await?;
    ///
    /// issued.plain_text_token.expose(); // show it once
    /// ```
    fn create_token(&self, name: impl Into<String>) -> PendingToken<'_, Self> {
        PendingToken::new(self, name.into())
    }

    /// The holder's tokens, newest first, expired ones too.
    fn tokens(&self) -> impl Future<Output = laravel::Result<Vec<ApiToken>>> + Send {
        let (kind, id) = (self.holder_kind(), stored_holder_id(self));

        async move { ApiToken::held_by(kind, id?).await }
    }

    /// Revokes every token of the holder, such as when their password changes or they sign in on a new device.
    /// Returns how many there were.
    fn revoke_tokens(&self) -> impl Future<Output = laravel::Result<u64>> + Send {
        revoke_tokens_of(std::slice::from_ref(self))
    }

    /// Forgets the holder, which is being deleted: revokes its tokens and dispatches [`TokenHolderDeleted`], so what
    /// other packages keep for it goes too, such as the OAuth clients acting for it. Returns how many tokens there
    /// were.
    ///
    /// Call it in the transaction that deletes the holder, so the holder and all that was kept for it are gone
    /// together, or none of it is.
    ///
    /// ```ignore
    /// db::transaction(async |_| {
    ///     user.forget_token_holder().await?;
    ///     user.delete().await
    /// })
    /// .await?;
    /// ```
    fn forget_token_holder(&self) -> impl Future<Output = laravel::Result<u64>> + Send {
        let kind = self.holder_kind();

        async move {
            let holder_id = stored_holder_id(self)?;

            db::transaction(async |_| {
                let revoked = self.revoke_tokens().await?;
                TokenHolderDeleted {
                    holder_type: kind.to_owned(),
                    holder_id,
                }
                .dispatch()
                .await?;

                Ok(revoked)
            })
            .await
        }
    }
}

/// The holder's key as its tokens store it in `holder_id`, such as for a log of what a token did.
///
/// # Errors
///
/// When the key doesn't fit a signed 64-bit integer: such a holder can't hold a token.
pub fn stored_holder_id(holder: &impl HasApiTokens) -> laravel::Result<i64> {
    holder
        .token_holder_id()
        .try_into()
        .map_err(|_too_large| laravel::Error::msg("A token holder's key must fit a signed 64-bit integer."))
}

/// How a holder's tokens are used, from [`token_use_of`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TokenUse {
    /// How many tokens the holder has, expired ones too, as [`tokens`](HasApiTokens::tokens) lists them.
    pub count: u64,
    /// When a client last used one of them; `None` while none was used.
    pub last_used_at: Option<Timestamp>,
}

/// How the tokens of each of `holders` are used, in their order, such as for a list of service accounts: one query
/// for all of them, whatever their kinds. A holder without tokens has a `count` of 0.
///
/// A query binds one value for each holder, and databases limit how many it may bind: 65 535 on PostgreSQL. Give
/// tens of thousands of holders in parts; more at once fail with the database's error and change nothing.
///
/// ```ignore
/// let used = token_use_of(&accounts).await?;
///
/// for (account, used) in accounts.iter().zip(used) {
///     println!("{}: {} tokens, last used {:?}", account.name, used.count, used.last_used_at);
/// }
/// ```
///
/// # Errors
///
/// When the tokens can't be read, such as for more holders than the database binds at once, or a holder's key doesn't
/// fit a signed 64-bit integer.
pub async fn token_use_of<H: HasApiTokens>(holders: &[H]) -> laravel::Result<Vec<TokenUse>> {
    let stored = stored_holders(holders)?;
    if stored.is_empty() {
        return Ok(Vec::new());
    }

    let used: HashMap<(String, i64), TokenUse> = db::table("api_tokens")
        .select(("holder_type", "holder_id", col("*").count(), col("last_used_at").max()))
        .filter(held_by_any(&stored))
        .group_by(["holder_type", "holder_id"])
        .get::<(String, i64, i64, Option<Timestamp>)>()
        .await?
        .into_iter()
        .map(|(kind, id, count, last_used_at)| {
            let count = count.unsigned_abs();

            ((kind, id), TokenUse { count, last_used_at })
        })
        .collect();

    Ok(stored
        .into_iter()
        .map(|(kind, id)| used.get(&(kind.to_owned(), id)).copied().unwrap_or_default())
        .collect())
}

/// Revokes every token of `holders`, such as of the accounts a clean-up deletes. Returns how many there were.
///
/// One transaction, whatever their kinds: the tokens are read under a lock and deleted by key, and
/// [`TokensRevoked`] is dispatched for each holder that had any. Each holder's kind comes from its
/// [`holder_kind`](HasApiTokens::holder_kind), so the tokens of another kind with the same key stay.
///
/// A query binds one value for each holder, and databases limit how many it may bind: 65 535 on PostgreSQL. Give
/// tens of thousands of holders in parts; more at once fail with the database's error and change nothing.
///
/// ```ignore
/// let inactive = User::query().filter(User::is_active.eq(false)).get().await?;
/// revoke_tokens_of(&inactive).await?;
/// ```
///
/// # Errors
///
/// When the tokens can't be deleted, such as for more holders than the database binds at once, or a holder's key
/// doesn't fit a signed 64-bit integer.
pub async fn revoke_tokens_of<H: HasApiTokens>(holders: &[H]) -> laravel::Result<u64> {
    let stored = stored_holders(holders)?;
    if stored.is_empty() {
        return Ok(0);
    }

    revoke_where(held_by_any(&stored)).await
}

/// Revokes every token of the holder of `kind` with key `id`. Returns how many there were.
///
/// For a page that names holders by kind and key, such as one that looks after the tokens of every kind of holder.
///
/// # Errors
///
/// When the tokens can't be deleted.
pub async fn revoke_tokens_held_by(kind: &str, id: i64) -> laravel::Result<u64> {
    revoke_where(ApiToken::holder_type.eq(kind) & ApiToken::holder_id.eq(id)).await
}

/// Deletes the tokens `selected` names in one transaction, and dispatches [`TokensRevoked`] for each holder that had
/// any. Returns how many there were.
///
/// They are read under a lock and deleted by key, so the events name exactly the tokens deleted: one issued meanwhile
/// stays, and of two revoking the same tokens at once, the second waits and finds none.
pub(crate) async fn revoke_where(selected: db::Condition) -> laravel::Result<u64> {
    db::transaction(async |_| {
        let tokens = ApiToken::query()
            .filter(selected.clone())
            .order_by(ApiToken::id)
            .lock_for_update()
            .get()
            .await?;

        let mut revoked = 0;
        for keys in tokens.chunks(KEYS_PER_QUERY) {
            let keys: Vec<i64> = keys.iter().map(|token| token.id).collect();
            revoked += ApiToken::query().filter(ApiToken::id.is_in(keys)).delete().await?;
        }

        let mut by_holder: BTreeMap<(String, i64), Vec<RevokedToken>> = BTreeMap::new();
        for token in tokens {
            by_holder
                .entry((token.holder_type, token.holder_id))
                .or_default()
                .push(RevokedToken {
                    id: token.id,
                    name: token.name,
                    resource: token.resource,
                });
        }
        for ((holder_type, holder_id), tokens) in by_holder {
            TokensRevoked {
                holder_type,
                holder_id,
                tokens,
            }
            .dispatch()
            .await?;
        }

        Ok(revoked)
    })
    .await
}

/// How many tokens one query deletes by key, well below the 65 535 values PostgreSQL binds at most.
const KEYS_PER_QUERY: usize = 10_000;

/// Each holder's kind and key as its tokens store them.
fn stored_holders<H: HasApiTokens>(holders: &[H]) -> laravel::Result<Vec<(&'static str, i64)>> {
    holders
        .iter()
        .map(|holder| Ok((holder.holder_kind(), stored_holder_id(holder)?)))
        .collect()
}

/// The tokens of any of these holders: for each kind, its keys in one list.
fn held_by_any(holders: &[(&'static str, i64)]) -> db::Condition {
    let mut keys_by_kind: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for &(kind, id) in holders {
        keys_by_kind.entry(kind).or_default().push(id);
    }

    db::any(
        keys_by_kind
            .into_iter()
            .map(|(kind, ids)| ApiToken::holder_type.eq(kind) & ApiToken::holder_id.is_in(ids)),
    )
}

/// Which of `asked` the holder may give, from [`HasApiTokens::grantable`]: only abilities that were asked, each once,
/// whatever an application's `grantable` returns, so a token never gains an ability through it.
pub(crate) async fn granted(holder: &impl HasApiTokens, asked: &[Ability]) -> laravel::Result<Vec<Ability>> {
    let given = holder.grantable(asked.to_vec()).await?;

    Ok(asked
        .iter()
        .copied()
        .filter(|ability| given.contains(ability))
        .collect())
}
