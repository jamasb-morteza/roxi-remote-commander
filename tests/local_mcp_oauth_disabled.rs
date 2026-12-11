#![cfg(feature = "local-mcp-oauth")]
// Separate ordinary app boot from the OAuth-specific global MCP registry.
use laravel::testing::prelude::*;

#[laravel::test]
async fn ordinary_application_has_no_local_oauth_endpoints_or_schema(app: Application) -> laravel::Result<()> {
    app.get("/.well-known/oauth-authorization-server")
        .await
        .assert_status(404);
    app.get("/oauth/authorize").await.assert_status(404);
    app.post("/oauth/token").await.assert_status(404);
    app.post("/api/mcp/process-admission")
        .json(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await
        .assert_status(404);

    let present = laravel::db::query!("SELECT to_regclass('public.mcp_local_account_bindings') IS NOT NULL")
        .scalar::<bool>()
        .await?
        .unwrap();
    assert!(!present);
    Ok(())
}
