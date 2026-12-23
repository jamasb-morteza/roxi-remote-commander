use laravel::db::Transaction;

// Only a token issued without a checksum, such as one an application moved over from before this package, may come
// without one: a token cut short of its checksum is refused even while `accept_tokens_without_checksum` is on.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("api_tokens", |table| {
            table.boolean("issued_without_checksum").default(false);
        })
        .await
}
