//! Console commands, so tokens can be looked after without any page: for a service account, in a deployment script,
//! or by the operator when a token has to go at once. They act as the operator, who may give any ability.

use std::time::Duration;

use laravel::console::{Console, command};

use crate::acting::{Acting, Holders};
use crate::settings::Settings;
use crate::{ApiToken, HasApiTokens, USER};

/// The holder of `kind` with key `id`, when there is one.
async fn holder(kind: String, id: i64) -> laravel::Result<Acting> {
    let holders = *laravel::resolve::<Holders>().await?;
    let Some(kind) = (holders.kind_exists)(kind.clone(), id).await? else {
        return Err(laravel::abort_with(
            404,
            format!("There is no holder of kind `{kind}` with the id {id}."),
        ));
    };

    Ok(Acting::by_operator(kind, id))
}

/// Issue a token and show it once.
#[command("api-tokens:issue")]
pub async fn issue(
    /// The holder's id, such as a user's.
    holder_id: i64,
    /// What the token is called, such as "Deployment".
    name: String,
    /// An ability the token gets; repeat it for more.
    #[arg(long = "ability")]
    abilities: Vec<String>,
    /// How many days it works; the application's choice when left out.
    #[arg(long)]
    days: Option<u16>,
    /// The holder's kind, when the application has more than its users.
    #[arg(long, default_value = USER)]
    kind: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let holder = holder(kind, holder_id).await?;
    let mut pending = holder.create_token(name).abilities_named(abilities);
    if let Some(days) = days {
        pending = pending.expires_in_days(days);
    }
    let issued = pending.await?;

    console.success(format!(
        "Token {} issued, working until {}. It is shown only now:",
        issued.token.id, issued.token.expires_at
    ));
    console.line(issued.plain_text_token.expose());

    Ok(())
}

/// List a holder's tokens.
#[command("api-tokens:list")]
pub async fn list(
    /// The holder's id, such as a user's.
    holder_id: i64,
    /// The holder's kind, when the application has more than its users.
    #[arg(long, default_value = USER)]
    kind: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let tokens = holder(kind, holder_id).await?.tokens().await?;

    console.table(
        ["Id", "Name", "Abilities", "Expires", "Last used"],
        tokens.into_iter().map(|token| {
            [
                token.id.to_string(),
                token.name,
                token.abilities.0.join(", "),
                token.expires_at.to_string(),
                token.last_used_at.map_or_default(|used| used.to_string()),
            ]
        }),
    );

    Ok(())
}

/// Revoke a token.
#[command("api-tokens:revoke")]
pub async fn revoke(
    /// The token's id, the number after its prefix.
    id: i64,
    console: &mut Console,
) -> laravel::Result<()> {
    ApiToken::query().find_or_fail(id).await?.revoke().await?;

    console.success(format!("Token {id} revoked."));

    Ok(())
}

/// Revoke every token of a holder. A holder that doesn't exist, such as under a misspelt kind, fails instead of
/// revoking nothing.
#[command("api-tokens:revoke-all")]
pub async fn revoke_all(
    /// The holder's id, such as a user's.
    holder_id: i64,
    /// The holder's kind, when the application has more than its users.
    #[arg(long, default_value = USER)]
    kind: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let revoked = holder(kind, holder_id).await?.revoke_tokens().await?;

    console.success(format!("{revoked} tokens revoked."));

    Ok(())
}

/// Delete the tokens that expired some time ago. Scheduled daily by the package.
#[command("api-tokens:prune-expired")]
pub async fn prune_expired(
    /// How many hours after expiring a token is kept, so its holder can still see that it expired; as long as the
    /// provider keeps them unless given.
    #[arg(long)]
    hours: Option<u32>,
    console: &mut Console,
) -> laravel::Result<()> {
    let keep_for = match hours {
        Some(hours) => Duration::from_hours(u64::from(hours)),
        None => laravel::resolve::<Settings>().await?.keep_expired_for,
    };
    let pruned = crate::delete_expired_for_longer_than(keep_for).await?;

    console.success(format!("{pruned} expired tokens deleted."));

    Ok(())
}
