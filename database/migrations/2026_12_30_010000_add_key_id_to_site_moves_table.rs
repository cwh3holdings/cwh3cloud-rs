use laravel::db::Transaction;

/// Which key a Site that moved here was given, so a renewal that was cut off can go on.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("site_moves", |table| {
            table.string("key_id").nullable();
        })
        .await
}
