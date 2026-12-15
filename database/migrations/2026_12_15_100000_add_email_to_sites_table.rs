use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("email_domains").default("[]");
            table.string("email_status").nullable();
            table.text("email_output").default("");
        })
        .await
}
