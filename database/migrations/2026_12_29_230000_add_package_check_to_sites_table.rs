use laravel::db::Transaction;

/// What the last look for security holes in the Site's packages found.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.jsonb("package_check").nullable();
        })
        .await
}
