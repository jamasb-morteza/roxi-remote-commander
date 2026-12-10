use crate::domains::quota::actions::request_quota;
use laravel::console::{Console, command};

/// Set an explicit account allowance within one organization.
#[command("roxi:quota:set")]
async fn set_quota(console: &mut Console) -> laravel::Result<()> {
    let org = console.ask("Organization UUID").required(true).await?;
    let actor: u64 = console
        .ask("Account user ID")
        .required(true)
        .await?
        .trim()
        .parse()
        .map_err(|_| laravel::abort(422))?;
    let value = console
        .ask("Request limit (nonnegative integer or unlimited)")
        .required(true)
        .await?;
    let limit = if value.trim() == "unlimited" {
        None
    } else {
        Some(value.trim().parse::<i64>().map_err(|_| laravel::abort(422))?)
    };
    let window = console
        .ask("UTC reset window (day, week, month)")
        .required(true)
        .await?;
    if console
        .confirm("Apply this request-count policy?")
        .default(false)
        .await?
    {
        request_quota::configure(org.trim(), actor, limit, window.trim()).await?;
        console.success("Request quota policy updated.");
    }
    Ok(())
}
