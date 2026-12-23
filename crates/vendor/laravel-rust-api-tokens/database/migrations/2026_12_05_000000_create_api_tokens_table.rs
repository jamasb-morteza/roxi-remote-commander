use laravel::db::Transaction;

// A token belongs to a holder of some kind, a user or a service account, by kind and key rather than by a foreign
// key to one table: nothing deletes a holder's tokens with it, the holder's `revoke_tokens` does.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("api_tokens", |table| {
            table.id();
            table.string("holder_type").length(32);
            table.big_integer("holder_id");
            table.string("name");
            table.string("secret_hash").length(64);
            table.jsonb("abilities");
            table.timestamp("expires_at");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
            // Listed and counted per holder...
            table.index(["holder_type", "holder_id"]);
            // ...and pruned by expiry.
            table.index(["expires_at"]);
        })
        .await
}
