use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("agent_tokens", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("name");
            table.string("token_hash").unique();
            table.timestamp("last_used_at").nullable();
            table.timestamps();
        })
        .await
}
