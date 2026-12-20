use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("certificate_asks", |table| {
            table.id();
            table.string("domain");
            table.string("answer");
            table.integer("times").default(1);
            table.timestamp("last_asked_at");
            table.timestamps();

            table.index(["domain", "id"]);
        })
        .await
}
