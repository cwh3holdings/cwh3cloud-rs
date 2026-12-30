use laravel::db::Transaction;

/// When the copy a Site left on the other server was seen to be gone.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("site_moves", |table| {
            table.timestamp("copy_removed_at").nullable();
        })
        .await
}
