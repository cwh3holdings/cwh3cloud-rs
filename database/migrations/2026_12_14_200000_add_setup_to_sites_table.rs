use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("setup_status").nullable();
            table.text("setup_output").default("");
        })
        .await
}
