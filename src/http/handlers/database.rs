use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::validation::invalid;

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

#[laravel::input]
#[validate(authenticated)]
pub struct Restore {
    #[validate(required)]
    backup: String,
}

/// Replaces the Site's database with one of its backups. The script backs up the database as it
/// is first, so the restore can be undone by restoring that.
pub async fn restore(site: Site, session: Session, Valid(form): Valid<Restore>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    if !site_database::is_backup_name(&form.backup) {
        invalid!(backup => "That isn't one of this Site's backups.");
    }
    if site.is_busy().await? {
        invalid!(backup => "Wait for the current setup, Deployment or Revert to finish, then restore.");
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "restore", &form.backup])
        .timeout(30.minutes())
        .run()
        .await?;
    session.flash("status", super::script_message(&result, "The restore didn't finish."));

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
