use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("cdn_domain").nullable();
            table.string("cdn_certificate_arn").nullable();
            table.string("cdn_distribution_id").nullable();
            table.string("cdn_distribution_domain").nullable();
            table.string("cdn_status").nullable();
            table.text("cdn_output").default("");
        })
        .await
}
