//! The package's one switch: whether the routes for looking after one's tokens answer.

use laravel::feature::{RequireFeature, flag};

/// The package's switch, stored application-wide under `api_tokens`, on unless switched off.
///
/// Off, API tokens are gone: every route of [`routes`](crate::routes) answers `404`, as a path that doesn't exist,
/// [`menu`](crate::menu) lists nothing, and no token signs anyone in. [`ApiTokenGuard`](crate::ApiTokenGuard) and
/// [`authenticate`](crate::authenticate) still run and turn every token away, so a program that uses one, such as an
/// MCP client or an agent signed in through OAuth, gets `401`; they never let a request through unchecked. The tokens
/// stay and work again, with their expiry unchanged, once it is back on. To stop one holder's tokens, answer no in
/// [`may_use_tokens`](crate::HasApiTokens::may_use_tokens).
///
/// ```ignore
/// use laravel::feature;
///
/// feature::deactivate(laravel_rust_api_tokens::management).await?;
/// ```
#[flag(name = "api_tokens")]
pub fn management() -> bool {
    true
}

/// Lets the package's routes answer while [`management`] is on, and `404` otherwise.
pub(crate) fn while_switched_on() -> RequireFeature<management> {
    RequireFeature::new(management).otherwise(async || laravel::abort(404))
}
