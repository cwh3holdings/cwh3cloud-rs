use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("site_commands", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.text("command");
            table.jsonb("arguments");
            table.string("status");
            table.text("output").nullable();
            table.integer("exit_code").nullable();
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["site_id", "id"]);
        })
        .await
}
