use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("deployments", |table| {
            table.string("trigger").default("manual");
        })
        .await
}
