use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::{postgres, site_database};

/// The Site's database: its size, connections and owner, and its tables (never their rows).
pub async fn show(site: Site) -> laravel::Result<Page> {
    let database = postgres::status()
        .await
        .and_then(|status| status.databases.into_iter().find(|database| database.name == site.name));
    let tables = if site.is_console() {
        site_database::console_tables().await
    } else {
        site_tables(&site).await?
    };

    Ok(inertia::render(
        "sites/Database",
        props! {
            database,
            tables,
            site,
        },
    ))
}

/// The Site's tables, read by the server script as the Site's own database role.
async fn site_tables(site: &Site) -> laravel::Result<Option<Vec<site_database::Table>>> {
    let result = Process::new(["sudo", "-n", site_database::SCRIPT, &site.name, "schema"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result
        .successful()
        .then(|| site_database::tables(&result.output()))
        .flatten())
}
