use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("storage_bucket").nullable();
            table.string("storage_status").nullable();
            table.text("storage_output").default("");
        })
        .await
}
