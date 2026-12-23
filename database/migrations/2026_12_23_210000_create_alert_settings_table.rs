use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("alert_settings", |table| {
            table.id();
            table.string("email");
            table.string("from_address");
            table.text("outside_check_url").nullable();
            table.timestamp("tested_at").nullable();
            table.timestamps();
        })
        .await
}
