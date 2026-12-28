use laravel::db::Transaction;

/// Sites being moved here from another server's Console, and the token that Console gave for each.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_moves", |table| {
            table.id();
            table.string("site_name");
            table.string("from_console");
            table.text("token");
            table.timestamps();
        })
        .await
}
