use laravel::db::Transaction;

/// Giving a Site that moved here a new AWS key, so the one left on the other server stops working.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("site_moves", |table| {
            table.string("key_status").nullable();
            table.text("key_output").default("");
        })
        .await
}
