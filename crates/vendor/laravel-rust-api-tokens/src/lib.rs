//! Personal API tokens for Laravel for Rust applications.
//!
//! Early release: the API may still change before 1.0. Versions follow semver, so a change that breaks your code
//! comes with a new minor version (0.x) and a note in CHANGELOG.md. It is already in use in a real application.
//! Report vulnerabilities privately as described in [SECURITY.md].
//!
//! [SECURITY.md]: https://github.com/bastianhenneberg/laravel-rust-api-tokens/blob/main/SECURITY.md
//!
//! A holder, usually a user, issues bearer tokens for programs and devices. Each token acts as its holder within its
//! abilities, always expires, and can be revoked at any time. Requests send it in `Authorization: Bearer`; routes
//! take it through [`ApiTokenGuard`] and [`RequireAbilities`], and answer as RFC 6750 asks.
//!
//! Tokens look like `lrt_42_<40 letters and digits><6 checksum characters>`, so secret scanners recognise a leaked
//! one, and only a SHA-256 hash of the secret is stored.
#![warn(
    missing_docs,
    missing_debug_implementations,
    clippy::clone_on_ref_ptr,
    clippy::missing_errors_doc,
    clippy::must_use_candidate
)]

mod ability;
mod acting;
mod commands;
pub mod events;
mod guard;
mod holder;
mod issue;
mod menu;
mod messages;
mod middleware;
mod plain;
mod settings;
mod switch;
mod token;
pub mod tokens;
#[cfg(feature = "ui")]
mod ui;

use std::time::Duration;

use laravel::auth::{Authenticatable, Authenticate};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::middleware::Throttle;
use laravel::prelude::*;

pub use ability::{Abilities, Ability};
pub use guard::{
    ApiTokenGuard, Authentication, CurrentToken, Rejection, authenticate, authenticate_for, current_token,
};
pub use holder::{
    HasApiTokens, TokenUse, USER, revoke_tokens_held_by, revoke_tokens_of, stored_holder_id, token_use_of,
};
pub use issue::{NewAccessToken, PendingToken, PlainTextToken};
pub use menu::{MenuItem, menu};
pub use messages::{
    ABILITY_NOT_GRANTABLE, LIFETIME_OUT_OF_RANGE, MESSAGES, MISSING_ABILITY, SEVERAL_TOKENS, TOKEN_IN_URL,
    TOO_MANY_TOKENS, UNAUTHENTICATED, UNKNOWN_ABILITY,
};
pub use middleware::RequireAbilities;
pub use switch::management;
pub use token::ApiToken;
#[cfg(feature = "ui")]
pub use ui::assert_ui_current;

use crate::acting::Holders;
use crate::plain::WithoutChecksum;
use crate::settings::Settings;

laravel::db::migrations!(fn migrations = "database/migrations");

/// Registers the package's table, its guard for the holder type `U`, its commands and the application's choices;
/// add it in the app's `with_providers`.
///
/// ```ignore
/// providers.add(
///     ApiTokensServiceProvider::new::<User>()
///         .prefix("cm")
///         .abilities(Abilities::new([Ability::new("posts:read", "Read posts").preselected()])),
/// );
/// ```
#[derive(Debug)]
pub struct ApiTokensServiceProvider {
    settings: Settings,
    holders: Holders,
    register_guard: fn(&mut Registrar),
}

impl ApiTokensServiceProvider {
    /// The provider for an application whose tokens are held by `U`, usually its `User`.
    #[must_use]
    pub fn new<U: HasApiTokens + Authenticatable>() -> Self {
        Self {
            settings: Settings::default(),
            holders: Holders::of::<U>(),
            register_guard: |app| {
                app.instance(ApiTokenGuard::<U>::default());
            },
        }
    }

    /// How every token begins, such as `cm` for `cm_42_…`: 1 to 16 lowercase letters and digits, `lrt` unless set.
    /// Secret scanners look for it, so pick one that tells your application's tokens apart. Changing it later ends no
    /// token: the checksum covers the prefix a token was issued with.
    #[must_use]
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.prefix = prefix.into();
        self
    }

    /// The abilities a token may be given, in the order the token page shows them.
    #[must_use]
    pub fn abilities(mut self, abilities: Abilities) -> Self {
        self.settings.abilities = abilities;
        self
    }

    /// How many days a token works unless its holder chooses otherwise: 90 unless set.
    #[must_use]
    pub fn lifetime_in_days(mut self, days: u16) -> Self {
        self.settings.lifetime_days = days;
        self
    }

    /// How many days a token may work at most: 365 unless set. There are no tokens that never expire.
    #[must_use]
    pub fn max_lifetime_in_days(mut self, days: u16) -> Self {
        self.settings.max_lifetime_days = days;
        self
    }

    /// How many working tokens a holder may have at once: 20 unless set. Each is a key to the account, so a
    /// forgotten heap of them is a risk nobody looks after; expired tokens don't count.
    #[must_use]
    pub fn max_tokens_per_holder(mut self, tokens: u64) -> Self {
        self.settings.max_tokens_per_holder = tokens;
        self
    }

    /// How many tokens from one address are looked up at once: 100 unless set. More at the same moment get `429`,
    /// working ones too. A working token gives its place back when its lookup ends, so clients that send in parallel
    /// from one address, such as agents behind a NAT, get in up to this number; a failed one keeps it, so guesses
    /// that arrive together stop after about this many lookups.
    #[must_use]
    pub fn max_lookups_at_once(mut self, count: u32) -> Self {
        self.settings.max_lookups_at_once = count;
        self
    }

    /// Keep expired tokens for `age` after they expired; 24 hours unless set, so their holder can still see that
    /// they expired. The package deletes older ones every day with `api-tokens:prune-expired`, which it schedules on
    /// one runner.
    #[must_use]
    pub fn keep_expired_for(mut self, age: impl Into<laravel::time::ExactDuration>) -> Self {
        self.settings.keep_expired_for = *age.into();
        self
    }

    /// Delete expired tokens every day at `time`, `HH:MM` in UTC; 03:17 unless set. An invalid time keeps the
    /// application from starting.
    #[must_use]
    pub fn prune_daily_at(mut self, time: impl Into<String>) -> Self {
        self.settings.prune_at = time.into();
        self
    }

    /// Lets in tokens without a checksum, `<prefix>_<id>_<secret>`, such as those an application issued before it
    /// used this package, but only those issued that way: rows the application marks `issued_without_checksum` when
    /// it moves them into `api_tokens`. A token the package issued is refused without its checksum, like a wrong one.
    /// Only for moving over: a new application never needs it, and its tokens keep one format.
    #[must_use]
    pub fn accept_tokens_without_checksum(mut self) -> Self {
        self.settings.without_checksum = WithoutChecksum::Accepted;
        self
    }
}

impl ServiceProvider for ApiTokensServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.discover(env!("CARGO_CRATE_NAME"));
        app.instance(self.settings.clone());
        app.instance(self.holders);
        (self.register_guard)(app);
        app.schedule()
            .command("api-tokens:prune-expired")
            .daily_at(&self.settings.prune_at)
            .on_one_runner();
    }

    fn boot(&self, _app: &Container) -> impl Future<Output = laravel::Result<()>> + Send {
        std::future::ready(self.settings.check())
    }
}

/// The routes with which the signed-in user looks after their own tokens, under `/api-tokens`.
///
/// They answer while [`management`] is on, and bring the framework's `Authenticate` with them: a guest is sent to the
/// login page and comes back afterwards. Mount them under the prefix of the application's own settings:
///
/// ```ignore
/// route.prefix("/settings").group(laravel_rust_api_tokens::routes);
/// ```
///
/// Issuing a token asks for the user's password and is limited to 6 attempts a minute.
pub fn routes(route: &mut Router) {
    route
        .middleware((switch::while_switched_on(), Authenticate))
        .group(|route| {
            route.get("/api-tokens", tokens::index);
            route
                .post("/api-tokens", tokens::store)
                .middleware(Throttle::per_minute(6).bucket("api-tokens"));
            route.delete("/api-tokens", tokens::destroy_all);
            route.delete("/api-tokens/{api_token}", tokens::destroy);
        });
}

/// Deletes the tokens that expired more than `hours` ago, as `api-tokens:prune-expired` does. Returns how many.
///
/// # Errors
///
/// When the tokens can't be deleted.
pub async fn prune_expired(hours: u32) -> laravel::Result<u64> {
    delete_expired_for_longer_than(Duration::from_hours(u64::from(hours))).await
}

pub(crate) async fn delete_expired_for_longer_than(age: Duration) -> laravel::Result<u64> {
    let before = laravel::now().timestamp().checked_sub(age)?;

    ApiToken::query().filter(ApiToken::expires_at.lt(before)).delete().await
}
