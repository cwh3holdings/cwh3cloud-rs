use laravel::db::{self, Transaction};

use crate::support::site_commands;

#[derive(db::FromRow)]
struct CommandRow {
    id: i64,
    command: String,
    output: Option<String>,
}

/// Site commands' arguments can hold passwords, so they are kept encrypted from now on, and the
/// command shown on the Commands page hides the values of secret options. The arguments of
/// commands recorded before are dropped, and their shown command is hidden the same way.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE site_commands DROP COLUMN arguments")
        .statement()
        .await?;
    tx.query("ALTER TABLE site_commands ADD COLUMN arguments text NULL")
        .statement()
        .await?;

    let rows = tx
        .query("SELECT id, command, output FROM site_commands")
        .select_as::<CommandRow>()
        .await?;
    for row in rows {
        let Ok(arguments) = site_commands::arguments(&row.command) else {
            continue;
        };
        let (shown, secrets) = site_commands::redacted(&arguments);
        if secrets.is_empty() {
            continue;
        }
        let output = row.output.map(|output| site_commands::hide_secrets(&output, &secrets));
        tx.query("UPDATE site_commands SET command = $1, output = $2 WHERE id = $3")
            .bind(site_commands::line(&shown))
            .bind(output)
            .bind(row.id)
            .statement()
            .await?;
    }

    Ok(())
}
