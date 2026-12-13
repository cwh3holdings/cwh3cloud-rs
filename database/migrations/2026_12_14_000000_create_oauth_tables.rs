use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("oauth_clients", |table| {
            table.id();
            table.string("client_id").unique();
            table.string("name");
            table.jsonb("redirect_uris").default("[]");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("oauth_codes", |table| {
            table.id();
            table.foreign_id("oauth_client_id").constrained().cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("code_hash").unique();
            table.string("code_challenge");
            table.text("redirect_uri");
            table.timestamp("expires_at");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("oauth_grants", |table| {
            table.id();
            table.foreign_id("oauth_client_id").constrained().cascade_on_delete();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("access_token_hash").unique();
            table.timestamp("access_expires_at");
            table.string("refresh_token_hash").unique();
            table.timestamp("refresh_expires_at");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
        })
        .await
}
