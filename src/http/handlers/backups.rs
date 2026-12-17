use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::validation::invalid;

use crate::models::Site;
use crate::support::site_database::{self, SCRIPT};

/// The Site's database backups, with Back up now and Restore.
pub async fn index(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "backups"])
        .timeout(30.seconds())
        .run()
        .await?;
    let backups = result.successful().then(|| site_database::backups(&result.output()));
    let info = Process::new(["sudo", "-n", SCRIPT, &site.name, "info"])
        .timeout(30.seconds())
        .run()
        .await?;
    // Where new backups are kept: in S3, or only on the Shared Server. None when it couldn't tell.
    let backups_in_s3 = info
        .successful()
        .then(|| site_database::info(&info.output()).backups_in_s3)
        .flatten();

    Ok(inertia::render(
        "sites/Backups",
        props! {
            backups,
            backups_in_s3,
            site,
        },
    ))
}

/// Backs up the Site's database now, as the nightly backup does.
pub async fn store(site: Site, session: Session) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "backup"])
        .timeout(10.minutes())
        .run()
        .await?;
    session.flash("status", super::script_message(&result, "The backup didn't finish."));

    Ok(redirect!(index, &site))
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

    Ok(redirect!(index, &site))
}
