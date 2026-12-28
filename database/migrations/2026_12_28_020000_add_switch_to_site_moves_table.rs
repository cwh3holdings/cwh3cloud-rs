use laravel::db::Transaction;

/// Switching a Site's visitors over to this server, once its trial copy works.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("site_moves", |table| {
            table.string("switch_status").nullable();
            table.string("switch_step").nullable();
            table.text("switch_output").default("");
            table.timestamp("switch_step_at").nullable();
            table.jsonb("facts").nullable();
            table.string("old_address").nullable();
            table.timestamp("switched_at").nullable();
        })
        .await
}
