//! Who a request with a token is, answered as RFC 6750 asks.

use std::marker::PhantomData;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::auth::{Authenticatable, RequestGuard};
use laravel::cache;
use laravel::context::Context;
use laravel::db::Json;
use laravel::feature;
use laravel::http::header::{AUTHORIZATION, RETRY_AFTER, WWW_AUTHENTICATE};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::task;
use laravel_cache::rate_limit::Bucket;

use crate::ability::EVERY_ABILITY;
use crate::messages::{SEVERAL_TOKENS, TOKEN_IN_URL, UNAUTHENTICATED};
use crate::plain::{self, Presented};
use crate::settings::Settings;
use crate::{Ability, ApiToken, HasApiTokens};

/// Where the request's token is noted for its log lines, and those of the jobs it dispatches: its id, never the
/// secret.
const TOKEN_IN_LOGS: &str = "api_token_id";

/// Failed attempts allowed per address and minute before the guard stops looking tokens up.
const FAILED_ATTEMPTS: u32 = 30;

/// The request guard for routes that take API tokens: put it in front of them with the framework's
/// `Authenticate::via`, and `Authenticated<User>` is the token's holder.
///
/// ```ignore
/// use laravel::auth::Authenticate;
/// use laravel_rust_api_tokens::ApiTokenGuard;
///
/// route.middleware(Authenticate::via::<ApiTokenGuard<User>>()).group(|route| {
///     route.get("/me", users::me);
/// });
/// ```
///
/// A request without a token gets `401` with `WWW-Authenticate: Bearer`; one whose token doesn't work, for any
/// reason, `401` with `Bearer error="invalid_token"`; one with a token in the URL or more than one `Authorization`
/// header, `400` with `Bearer error="invalid_request"`. After 30 failed attempts in a minute from one address, `429`.
pub struct ApiTokenGuard<U>(PhantomData<fn() -> U>);

impl<U> Default for ApiTokenGuard<U> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<U> std::fmt::Debug for ApiTokenGuard<U> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ApiTokenGuard")
            .field(&std::any::type_name::<U>())
            .finish()
    }
}

impl<U: HasApiTokens + Authenticatable> RequestGuard for ApiTokenGuard<U> {
    type User = U;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<U>> {
        match authenticate::<U>(request).await? {
            Ok(authenticated) => Ok(Some(authenticated.holder)),
            Err(rejection) => Err(rejection.into_error()),
        }
    }
}

/// A token that works and its holder.
#[derive(Debug)]
#[non_exhaustive]
pub struct Authentication<U> {
    /// The token the request carries, with the abilities it has now: those its holder may still give.
    pub token: ApiToken,
    /// Whom it acts as.
    pub holder: U,
}

/// Why a request isn't let in by its token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rejection {
    /// It carries no token.
    Missing,
    /// It carries a token in the URL, where logs, proxies and browser histories keep it (RFC 6750 §5.3).
    InUrl,
    /// It carries more than one `Authorization` header, which a proxy in front may read differently than the
    /// application (RFC 9110 §5.3).
    SeveralHeaders,
    /// Its token doesn't work: misshapen, wrong, expired, revoked, or its holder is gone or may not use tokens. Which
    /// one is not told.
    Invalid,
}

impl Rejection {
    /// The answer RFC 6750 §3.1 gives: the status, `WWW-Authenticate` and a message.
    pub fn into_error(self) -> laravel::Error {
        let (status, message, challenge) = match self {
            Rejection::Missing => (401, UNAUTHENTICATED, "Bearer"),
            Rejection::Invalid => (401, UNAUTHENTICATED, r#"Bearer error="invalid_token""#),
            Rejection::InUrl => (400, TOKEN_IN_URL, r#"Bearer error="invalid_request""#),
            Rejection::SeveralHeaders => (400, SEVERAL_TOKENS, r#"Bearer error="invalid_request""#),
        };

        laravel::abort_with(status, message).with_header(WWW_AUTHENTICATE, challenge)
    }
}

/// The token a request carries in `Authorization: Bearer` and its holder, when it works; the reason otherwise.
///
/// While the package is [switched off](crate::management), no token works: even a working one gets
/// [`Rejection::Invalid`] and isn't marked as used. The switch is read only once the token and its holder are found, so
/// a guess stores no switch.
///
/// The guard asks this; call it yourself where a route answers a missing token its own way, such as MCP's
/// `resource_metadata`. A working token is noted as used and as the request's token, for [`CurrentToken`]. It keeps
/// only the abilities its holder may still give, asked of [`HasApiTokens::grantable`] on every request, so taking a
/// right away from a holder takes it from their tokens at once.
///
/// # Errors
///
/// `429` with `Retry-After` after too many failed attempts from the request's address, or while as many of its tokens
/// as the application allows are looked up at once; or when the token or its holder can't be read.
///
/// A token bound to a resource doesn't work here: [`authenticate_for`] lets it in at its resource.
pub async fn authenticate<U: HasApiTokens>(request: &mut Request) -> laravel::Result<Result<Authentication<U>, Rejection>> {
    authenticate_at(request, None).await
}

/// As [`authenticate`], for the route that is `resource`, such as `https://example.com/mcp`.
///
/// It also lets in the tokens an authorization server bound to that resource (RFC 8707), and no token bound to
/// another one.
///
/// # Errors
///
/// As [`authenticate`].
pub async fn authenticate_for<U: HasApiTokens>(
    request: &mut Request,
    resource: &str,
) -> laravel::Result<Result<Authentication<U>, Rejection>> {
    authenticate_at(request, Some(resource)).await
}

async fn authenticate_at<U: HasApiTokens>(
    request: &mut Request,
    resource: Option<&str>,
) -> laravel::Result<Result<Authentication<U>, Rejection>> {
    if has_token_in_url(request) {
        return Ok(Err(Rejection::InUrl));
    }
    if request.headers().get_all(AUTHORIZATION).iter().nth(1).is_some() {
        return Ok(Err(Rejection::SeveralHeaders));
    }
    let Some(plain) = request.bearer_token() else {
        return Ok(Err(Rejection::Missing));
    };

    // A token whose shape or checksum is wrong fails without asking anyone, so it costs no lookup and doesn't count
    // against the address: a client sending a broken token doesn't lock out the others behind the same proxy...
    let settings = laravel::resolve::<Settings>().await?;
    let Some(presented) = plain::parse(plain, settings.without_checksum) else {
        return Ok(Err(Rejection::Invalid));
    };

    // Failures count on their own, so over their limit nothing is looked up. A place among the lookups running at once
    // keeps guesses that arrive together from all being looked up before the first one fails...
    let address = request.ip();
    let failures = format!("api-tokens:{address}");
    let failure_limit = Limit::per_minute(FAILED_ATTEMPTS);
    rate_limit::check(&failures, failure_limit).await??;
    let place = LookupPlace::take(&format!("api-tokens-lookups:{address}"), settings.max_lookups_at_once).await?;

    let found = working::<U>(presented, resource).await?;
    let Some(mut authentication) = found else {
        place.keep();
        // Every failure counts, also past the limit: guesses that slipped in together make the address wait longer,
        // so that over time no more than the limit are looked up...
        if let Err(error) = rate_limit::hit(&failures, failure_limit).await {
            return Err(crowded(&failures, error).await);
        }
        return Ok(Err(Rejection::Invalid));
    };
    place.give_back().await;
    // Switched off, no token signs anyone in: the check still runs and turns even a working token away, unmarked. Read
    // only once the token works, so that a guess stores no switch, and after its holder, whom the application may have
    // read every switch with already...
    if !feature::active(crate::management).await? {
        return Ok(Err(Rejection::Invalid));
    }

    authentication.token.mark_used().await?;
    authentication.token.abilities = Json(still_given(&authentication, &settings).await?);
    laravel::context::add(TOKEN_IN_LOGS, authentication.token.id);
    *let_in().await.lock().unwrap_or_else(PoisonError::into_inner) = Some(authentication.token.clone());

    Ok(Ok(authentication))
}

/// The token the request was let in with, kept with the request alone: remembered for this request like every
/// `once` value, so unlike the values of its context a job it dispatches never starts with it.
#[laravel::once]
async fn let_in() -> Arc<Mutex<Option<ApiToken>>> {
    Arc::default()
}

/// A place among the lookups an address runs at once, given back when the lookup ends, also when the request is
/// dropped halfway, such as when its client goes away. A request dropped while the cache is taking its place leaves
/// that place to come back in time, as the bucket isn't handed over yet.
struct LookupPlace(Option<Bucket>);

impl LookupPlace {
    /// # Errors
    ///
    /// `429` with `Retry-After` when the address has no place left, or when so many lookups take and give back
    /// places at once that the limit keeps changing under this one: the address is crowded either way. Other errors
    /// of the cache, such as when it can't be reached, stay errors.
    async fn take(key: &str, at_once: u32) -> laravel::Result<Self> {
        match Bucket::new(key, Limit::per_minute(at_once)).attempt().await {
            Ok(Ok((_, place))) => Ok(Self(Some(place))),
            Ok(Err(full)) => Err(full.into()),
            Err(error) => Err(crowded(key, error).await),
        }
    }

    fn keep(mut self) {
        self.0 = None;
    }

    /// Gives the place back, or leaves it to come back in time when the cache doesn't take it: the lookup is done, and
    /// its answer shouldn't depend on that.
    async fn give_back(mut self) {
        if let Some(place) = self.0.take()
            && let Err(error) = place.give_back().await
        {
            tracing::warn!(%error, "A request's place among the token lookups comes back only in time.");
        }
    }
}

/// A limit's `error` as the answer: when the cache still answers, the limit only kept changing under this request
/// because so many from its address arrived at once, and it waits a second like one over the limit; otherwise the
/// cache's error stands.
async fn crowded(key: &str, error: laravel::Error) -> laravel::Error {
    if cache::has(key).await.is_ok() {
        return laravel::abort(429).with_header(RETRY_AFTER, "1");
    }

    error
}

impl Drop for LookupPlace {
    // Outside the application, as in a task it doesn't know, the limit hands the place out again in time on its own...
    fn drop(&mut self) {
        if let Some(place) = self.0.take()
            && Context::current().is_some()
            && let Err(error) = task::background(async move {
                LookupPlace(Some(place)).give_back().await;
                Ok(())
            })
        {
            tracing::warn!(%error, "A dropped request's place among the token lookups comes back only in time.");
        }
    }
}

/// The token's abilities its holder may still give: a token never does more than its holder may now. Every ability
/// stays only while the holder may give every declared one; otherwise it stands for those they still may.
async fn still_given<U: HasApiTokens>(
    authentication: &Authentication<U>,
    settings: &Settings,
) -> laravel::Result<Vec<String>> {
    let token = &authentication.token;
    let held: Vec<Ability> = settings
        .abilities
        .iter()
        .copied()
        .filter(|ability| token.can(*ability))
        .collect();
    let given = crate::holder::granted(&authentication.holder, &held).await?;
    if token.has_every_ability() && given.len() == settings.abilities.len() {
        return Ok(vec![EVERY_ABILITY.to_owned()]);
    }

    Ok(given.iter().map(|ability| ability.name().to_owned()).collect())
}

async fn working<U: HasApiTokens>(
    presented: Presented<'_>,
    resource: Option<&str>,
) -> laravel::Result<Option<Authentication<U>>> {
    let Some(token) = ApiToken::find_once(presented.id).await? else {
        return Ok(None);
    };
    if !token.has_secret(presented.secret)
        || (!presented.has_checksum && !token.may_come_without_checksum())
        || token.is_expired()
        || token.resource.as_deref().is_some_and(|bound| Some(bound) != resource)
    {
        return Ok(None);
    }
    let Ok(key) = U::Key::try_from(token.holder_id) else {
        return Ok(None);
    };
    let Some(holder) = U::find_token_holder(&token.holder_type, key).await? else {
        return Ok(None);
    };
    if !token.is_held_by(&holder) || !holder.may_use_tokens().await? {
        return Ok(None);
    }

    Ok(Some(Authentication { token, holder }))
}

/// Whether the query string has `access_token`, however it is spelled in percent-encoding.
fn has_token_in_url(request: &mut Request) -> bool {
    request
        .uri()
        .query()
        .is_some_and(|query| form_urlencoded::parse(query.as_bytes()).any(|(name, _)| name == "access_token"))
}

/// The token the request was let in with, by [`ApiTokenGuard`] or [`authenticate`]. A handler that takes it answers
/// `401` to a request let in some other way, such as by the session or by `acting_as` in a test.
///
/// ```ignore
/// pub async fn logout(token: CurrentToken) -> laravel::Result<NoContent> {
///     token.revoke().await?;
///     Ok(NoContent)
/// }
/// ```
#[derive(Debug, Clone)]
pub struct CurrentToken(ApiToken);

impl CurrentToken {
    /// Revokes the token, such as when its client signs out.
    ///
    /// # Errors
    ///
    /// When the token can't be deleted.
    pub async fn revoke(self) -> laravel::Result<()> {
        self.0.revoke().await
    }

    /// The token itself.
    #[must_use]
    pub fn into_token(self) -> ApiToken {
        self.0
    }
}

impl std::ops::Deref for CurrentToken {
    type Target = ApiToken;

    fn deref(&self) -> &ApiToken {
        &self.0
    }
}

impl<S: Send + Sync> laravel::axum::extract::FromRequestParts<S> for CurrentToken {
    type Rejection = laravel::Error;

    async fn from_request_parts(_parts: &mut laravel::axum::http::request::Parts, _state: &S) -> laravel::Result<Self> {
        current_token()
            .await?
            .map(Self)
            .ok_or_else(|| Rejection::Missing.into_error())
    }
}

/// The token the current request was let in with, if it was let in by one, with the abilities it has now: those its
/// holder may still give.
///
/// # Errors
///
/// When the token can't be read.
pub async fn current_token() -> laravel::Result<Option<ApiToken>> {
    let token = let_in().await.lock().unwrap_or_else(PoisonError::into_inner).clone();

    Ok(token)
}
