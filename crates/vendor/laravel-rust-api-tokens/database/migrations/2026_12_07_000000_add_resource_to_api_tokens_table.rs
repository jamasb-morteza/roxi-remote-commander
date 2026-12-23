use laravel::db::Transaction;

// A token an authorization server issues for one resource, such as an MCP endpoint, opens only that resource
// (RFC 8707). Tokens issued before have none and open what they opened.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("api_tokens", |table| {
            table.string("resource").length(2048).nullable();
        })
        .await
}
