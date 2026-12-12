use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("sites", |table| {
            table.id();
            table.string("name").unique();
            table.string("repository");
            table.string("branch").default("main");
            table.string("domain").unique();
            table.integer("port").unique();
            table.boolean("auto_deploy").default(false);
            table.string("live_release").nullable();
            table.string("live_commit").nullable();
            table.timestamp("deployed_at").nullable();
            table.timestamps();
        })
        .await
}
