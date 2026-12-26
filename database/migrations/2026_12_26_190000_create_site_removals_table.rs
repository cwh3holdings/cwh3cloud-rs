use laravel::db::Transaction;

/// A Site can be taken offline, and removed in steps. What is recorded about a removal isn't tied
/// to the Site's row, because it is there after the Site is gone.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.timestamp("offline_at").nullable();
        })
        .await?;
    tx.schema()
        .create("site_removals", |table| {
            table.id();
            table.string("site_name").index();
            table.string("action");
            table.string("status");
            table.text("output").default("");
            table.string("backup").nullable();
            table.boolean("backup_in_s3").default(false);
            table.string("kept_folder").nullable();
            table.jsonb("items");
            table.jsonb("leftovers");
            table.timestamp("removing_at").nullable();
            table.timestamp("removed_at").nullable();
            table.timestamps();
        })
        .await
}
