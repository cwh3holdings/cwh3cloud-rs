use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("aliases").default("[]");
            table.jsonb("redirect_domains").default("[]");
        })
        .await
}
