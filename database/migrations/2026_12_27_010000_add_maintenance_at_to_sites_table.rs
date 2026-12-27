use laravel::db::Transaction;

/// A Site can be put in maintenance mode: visitors see a maintenance page while its app runs.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.timestamp("maintenance_at").nullable();
        })
        .await
}
