use crate::{domains::identity::actions::local_mcp, models::User};
use laravel::console::{Console, command};

/// Validate explicitly enabled production first-party MCP OAuth configuration.
#[command("roxi:mcp:ready")]
async fn mcp_ready(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(
        crate::config::alpha_web::production_operations_enabled() && crate::mcp::local_oauth::enabled(),
        422,
    )?;
    let resource = crate::mcp::local_oauth::resource();
    console.line(format!("MCP OAuth resource: {resource}"));
    console.success("Production first-party MCP OAuth is configured.");
    Ok(())
}

/// Bind a verified local account to an organization with read, write, and process MCP scopes.
#[command("roxi:mcp:admit-owner")]
async fn admit_owner(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 403)?;
    let email = console
        .ask("Verified account email")
        .required(true)
        .await?
        .trim()
        .to_lowercase();
    let org = console.ask("Organization UUID").required(true).await?.trim().to_owned();
    let user = User::query()
        .filter(User::email.eq(&email))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    laravel::abort_unless(user.email_verified_at.is_some(), 403)?;
    if !console
        .confirm("Admit this verified account with full MCP scopes (read, write, process)?")
        .default(false)
        .await?
    {
        return Ok(());
    }
    let id = local_mcp::admit_full(user.id, &org).await?;
    console.success(format!("MCP local account binding created: {id}"));
    Ok(())
}

/// Register a reviewed public OAuth 2.1 client for first-party MCP access.
#[command("roxi:mcp:client:register")]
async fn register_client(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 403)?;
    let name = console
        .ask("Client display name")
        .required(true)
        .await?
        .trim()
        .to_owned();
    let raw = console
        .ask("Exact redirect URI(s), comma-separated")
        .required(true)
        .await?;
    let redirects: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if !console
        .confirm("Register this public OAuth client?")
        .default(false)
        .await?
    {
        return Ok(());
    }
    let client_id = local_mcp::register_public_client(&name, &redirects).await?;
    console.success(format!("Registered public OAuth client_id: {client_id}"));
    Ok(())
}

/// Remove a registered public OAuth 2.1 client and invalidate its grants.
#[command("roxi:mcp:client:remove")]
async fn remove_client(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 403)?;
    let client_id = console
        .ask("Public OAuth client_id")
        .required(true)
        .await?
        .trim()
        .to_owned();
    if !console
        .confirm("Remove this public OAuth client and invalidate active grants?")
        .default(false)
        .await?
    {
        return Ok(());
    }
    local_mcp::remove_public_client(&client_id).await?;
    console.success("Public OAuth client removed.");
    Ok(())
}
