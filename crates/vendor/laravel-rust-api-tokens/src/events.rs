//! Events the package dispatches when tokens are issued or revoked, for the application's listeners, such as an audit
//! log. None carries a token's secret or its hash.
//!
//! Each is dispatched inside the transaction that issues or deletes the tokens. Listen with `#[listener(at_dispatch)]`
//! to act in that transaction, so the change and what the listener writes are kept or undone together. None says who
//! acted: a listener reads that from where it runs, as the request, command or job that issued or revoked the tokens.

use laravel::event::Event;
use laravel::time::Timestamp;

/// A token was issued.
#[derive(Debug, Clone, Event)]
#[non_exhaustive]
pub struct TokenIssued {
    /// What kind of holder it acts as, such as [`USER`](crate::USER).
    pub holder_type: String,
    /// Whom it acts as, among holders of that kind.
    pub holder_id: i64,
    /// The token's key.
    pub token_id: i64,
    /// What its holder calls it.
    pub name: String,
    /// The names of what it may be used for, sorted; `*` for everything.
    pub abilities: Vec<String>,
    /// When it stops working.
    pub expires_at: Timestamp,
    /// The one resource it opens, such as `https://example.com/mcp`, when it is bound to one.
    pub resource: Option<String>,
}

/// Tokens of one holder were revoked: one, or every one at once.
///
/// Revoking the tokens of several holders at once dispatches one for each holder that had any. Expired tokens that
/// [`prune_expired`](crate::prune_expired) deletes are no revocation and dispatch none.
#[derive(Debug, Clone, Event)]
#[non_exhaustive]
pub struct TokensRevoked {
    /// What kind of holder they acted as.
    pub holder_type: String,
    /// Whom they acted as.
    pub holder_id: i64,
    /// The tokens, oldest first.
    pub tokens: Vec<RevokedToken>,
}

/// A holder is being deleted, and with it everything kept for it: its tokens are revoked already, with
/// [`TokensRevoked`] dispatched just before this.
///
/// For what is built on tokens and keeps the holder's kind and key too, such as an OAuth client acting for the holder:
/// a listener `at_dispatch` removes it in the transaction that deletes the holder. Dispatched by
/// [`forget_token_holder`](crate::HasApiTokens::forget_token_holder), whether the holder had tokens or not.
#[derive(Debug, Clone, Event)]
#[non_exhaustive]
pub struct TokenHolderDeleted {
    /// What kind of holder it was.
    pub holder_type: String,
    /// Its key among holders of that kind.
    pub holder_id: i64,
}

/// A token as it was when it was revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RevokedToken {
    /// Its key.
    pub id: i64,
    /// What its holder called it.
    pub name: String,
    /// The one resource it opened, for a token issued [`for_resource`](crate::PendingToken::for_resource), such as an
    /// agent's for an MCP endpoint, which an authorization server replaces every hour.
    pub resource: Option<String>,
}
