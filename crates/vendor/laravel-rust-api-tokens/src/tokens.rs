//! The routes with which the signed-in user looks after their own tokens: `index`, `store`, `destroy` and
//! `destroy_all`.
//!
//! A client that asks for JSON gets JSON from every route: the tokens, `201` with the new token and its
//! `plain_text_token` (with `Cache-Control: no-store`), `204` after revoking, `422` with the errors by field. Without
//! the `ui` feature every client gets JSON.
//!
//! With the `ui` feature, a browser gets the page, and after a change the page gets `flash.toast`:
//! `{ "type": "success", "message": … }` with a key of the package's own wording, such as `api-tokens.created`, for
//! the application to translate and show. After issuing, `flash.api_token` holds the new token's `name` and `plain_text_token`, once.
#![expect(
    clippy::missing_errors_doc,
    reason = "route handlers: their errors become HTTP responses, not something a caller handles"
)]

use laravel::hash::Password;
use laravel::http::NoContent;
use laravel::http::header::CACHE_CONTROL;
#[cfg(feature = "ui")]
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::ValidRequest;
use serde::Serialize;

use crate::acting::{Acting, Holders};
use crate::{ApiToken, HasApiTokens};

/// A new token as the form or a JSON client sends it. The password proves that whoever asks is the user: a token
/// opens the account to whatever holds it.
#[laravel::input]
#[derive(Debug)]
#[validate(authenticated)]
pub struct NewToken {
    /// What the user calls it, such as "iPhone".
    #[validate(required)]
    pub name: String,
    /// The abilities it gets, each declared by the application and one the user may give.
    #[validate(distinct)]
    pub abilities: Option<Vec<String>>,
    /// How many days it works; the application's choice when left out.
    pub expires_in_days: Option<u16>,
    /// The user's password.
    #[validate(required, current_password)]
    pub current_password: Password,
}

/// The signed-in user, as the package acts for them.
async fn signed_in(request: &Request) -> laravel::Result<Acting> {
    let holders = *laravel::resolve::<Holders>().await?;

    (holders.signed_in)(request).await?.ok_or_else(|| laravel::abort(401))
}

/// What a change in the browser says, by the key of its wording in `vendor/api-tokens/toasts.ts`.
#[cfg(feature = "ui")]
#[derive(Clone, Copy, Serialize)]
enum Toast {
    #[serde(rename = "api-tokens.created")]
    Created,
    #[serde(rename = "api-tokens.revoked")]
    Revoked,
    #[serde(rename = "api-tokens.all_revoked")]
    AllRevoked,
}

/// A toast as the application shows it: `{ "type": "success", "message": … }`.
#[cfg(feature = "ui")]
#[derive(Serialize)]
#[serde(tag = "type", rename = "success")]
struct Success {
    message: Toast,
}

/// After a change in the browser: the token page, with a toast saying what happened.
#[cfg(feature = "ui")]
fn back_to_page(toast: Toast) -> laravel::Result<Response> {
    inertia::flash("toast", Success { message: toast })?;

    Ok(redirect!(index).into_response())
}

/// `GET /api-tokens`: the signed-in user's tokens, newest first.
pub async fn index(request: Request) -> laravel::Result<Response> {
    let user = signed_in(&request).await?;
    let tokens = user.tokens().await?;

    #[cfg(feature = "ui")]
    if !request.wants_json() {
        return page(&user, tokens).await;
    }

    Ok(Json(tokens).into_response())
}

/// The page, kept out of every cache: right after issuing it holds the new token's `plain_text_token`.
#[cfg(feature = "ui")]
async fn page(user: &Acting, tokens: Vec<ApiToken>) -> laravel::Result<Response> {
    let settings = laravel::resolve::<crate::settings::Settings>().await?;
    let mut rows = Vec::with_capacity(tokens.len());
    for token in tokens {
        rows.push(Row::new(token, &settings.abilities)?);
    }
    let abilities: Vec<&crate::Ability> = settings
        .abilities
        .iter()
        .filter(|ability| user.may_give(ability.name()))
        .collect();

    Ok(inertia::render(
        "vendor/api-tokens/tokens/Index",
        props! {
            tokens => rows,
            abilities => abilities,
            lifetimes => settings.offered_lifetimes(),
            lifetime => settings.lifetime_days,
            store => route!(store)?,
            revoke_all => route!(destroy_all)?,
        },
    )
    .into_response()
    .with_header(CACHE_CONTROL, "no-store"))
}

/// A token as the page lists it.
#[cfg(feature = "ui")]
#[derive(Serialize)]
struct Row {
    id: i64,
    name: String,
    abilities: Vec<Labelled>,
    created_at: laravel::time::Timestamp,
    last_used_at: Option<laravel::time::Timestamp>,
    expires_at: laravel::time::Timestamp,
    expired: bool,
    revoke: String,
}

#[cfg(feature = "ui")]
#[derive(Serialize)]
struct Labelled {
    name: String,
    label: Option<&'static str>,
}

#[cfg(feature = "ui")]
impl Row {
    fn new(token: ApiToken, declared: &crate::Abilities) -> laravel::Result<Self> {
        Ok(Self {
            revoke: route!(destroy, &token)?,
            expired: token.is_expired(),
            abilities: token
                .abilities
                .0
                .iter()
                .map(|name| Labelled {
                    label: declared.find(name).map(crate::Ability::label),
                    name: name.clone(),
                })
                .collect(),
            id: token.id,
            name: token.name,
            created_at: token.created_at,
            last_used_at: token.last_used_at,
            expires_at: token.expires_at,
        })
    }
}

/// A token just issued, as the page shows it once.
#[cfg(feature = "ui")]
#[derive(Serialize)]
struct Shown<'a> {
    name: &'a str,
    plain_text_token: &'a str,
}

/// A token just issued, as a JSON client gets it.
#[derive(Serialize)]
struct Issued<'a> {
    token: ApiToken,
    plain_text_token: &'a str,
}

/// `POST /api-tokens`: issue a token for the signed-in user, who confirms it with their password.
pub async fn store(input: ValidRequest<NewToken>) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let user = signed_in(&request).await?;
    let mut pending = user
        .create_token(form.name)
        .abilities_named(form.abilities.unwrap_or_default());
    if let Some(days) = form.expires_in_days {
        pending = pending.expires_in_days(days);
    }
    let issued = pending.await?;

    #[cfg(feature = "ui")]
    if !request.wants_json() {
        inertia::flash(
            "api_token",
            Shown {
                name: &issued.token.name,
                plain_text_token: issued.plain_text_token.expose(),
            },
        )?;
        return back_to_page(Toast::Created);
    }

    Ok(laravel::http::Created(Issued {
        token: issued.token,
        plain_text_token: issued.plain_text_token.expose(),
    })
    .into_response()
    .with_header(CACHE_CONTROL, "no-store"))
}

/// `DELETE /api-tokens/{api_token}`: revoke one of the signed-in user's tokens. Another's answers `404`.
pub async fn destroy(token: ApiToken, request: Request) -> laravel::Result<Response> {
    let user = signed_in(&request).await?;
    laravel::abort_unless(token.is_held_by(&user), 404)?;
    token.revoke().await?;

    #[cfg(feature = "ui")]
    if !request.wants_json() {
        return back_to_page(Toast::Revoked);
    }

    Ok(NoContent.into_response())
}

/// `DELETE /api-tokens`: revoke every token of the signed-in user.
pub async fn destroy_all(request: Request) -> laravel::Result<Response> {
    let user = signed_in(&request).await?;
    user.revoke_tokens().await?;

    #[cfg(feature = "ui")]
    if !request.wants_json() {
        return back_to_page(Toast::AllRevoked);
    }

    Ok(NoContent.into_response())
}
