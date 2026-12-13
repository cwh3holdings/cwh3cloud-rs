use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::site_database;

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-database";

/// The Site's database: its size, its tables (never their rows) and its backups.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let info = read(&site, "info").await?.map(|output| site_database::info(&output));
    let tables = read(&site, "schema")
        .await?
        .and_then(|output| site_database::tables(&output));
    let backups = read(&site, "backups")
        .await?
        .map(|output| site_database::backups(&output));

    Ok(inertia::render(
        "sites/Database",
        props! {
            info,
            tables,
            backups,
            site,
        },
    ))
}

/// Backs up the Site's database now, as the nightly backup does.
pub async fn backup(site: Site, session: Session) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "backup"])
        .timeout(10.minutes())
        .run()
        .await?;
    session.flash("status", super::script_message(&result, "The backup didn't finish."));

    Ok(redirect!(show, &site))
}

/// What the script printed, or `None` when it failed.
async fn read(site: &Site, action: &str) -> laravel::Result<Option<String>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, action])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| result.output().into_owned()))
}
