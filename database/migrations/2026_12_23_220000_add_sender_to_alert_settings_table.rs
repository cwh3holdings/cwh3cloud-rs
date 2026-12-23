use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("alert_settings", |table| {
            table.string("sender_key_id").nullable();
            table.text("sender_secret").nullable();
            table.boolean("needs_permission").default(false);
        })
        .await
}
