use laravel::db::Transaction;

/// Alerts are sent with the Console's own Email Service, so its key is kept with its Site.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("email_key_id").nullable();
            table.text("email_secret").nullable();
        })
        .await?;
    tx.schema()
        .alter("alert_settings", |table| {
            table.drop_column(["sender_key_id", "sender_secret", "needs_permission"]);
        })
        .await
}
