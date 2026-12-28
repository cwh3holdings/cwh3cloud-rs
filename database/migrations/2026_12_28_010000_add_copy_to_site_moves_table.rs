use laravel::db::Transaction;

/// A Site that is moving here is copied first. The copy is a Site like any other, marked with the
/// Console the real one is still on.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("moving_from").nullable();
        })
        .await?;
    tx.schema()
        .alter("site_moves", |table| {
            table.string("copy_status").nullable();
            table.text("copy_output").default("");
            table.timestamp("copy_started_at").nullable();
            table.boolean("handover_asked").default(false);
        })
        .await
}
