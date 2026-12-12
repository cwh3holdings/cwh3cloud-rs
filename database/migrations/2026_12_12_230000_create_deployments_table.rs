use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("deployments", |table| {
            table.id();
            table.foreign_id("site_id").constrained().cascade_on_delete();
            table.string("kind");
            table.string("status");
            table.string("build_tag").nullable();
            table.string("commit").nullable();
            table.string("release").nullable();
            table.text("output").nullable();
            table.timestamp("started_at").nullable();
            table.timestamp("finished_at").nullable();
            table.timestamps();

            table.index(["site_id", "id"]);
        })
        .await
}
