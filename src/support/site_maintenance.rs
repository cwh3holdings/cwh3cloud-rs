//! Maintenance mode: visitors of a Site get a "down for maintenance" page while its app runs. The
//! Shared Server's `cwh3-site-maintenance` does it, with Laravel's own `artisan down` for a PHP Site.

use laravel::model::update;
use laravel::prelude::*;
use laravel::process::{Process, ProcessResult};

use crate::models::Site;

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-maintenance";

/// Turns maintenance mode on or off, and records what the server then says, since a switch that
/// failed may have done its work.
pub async fn switch(site: &mut Site, on: bool) -> laravel::Result<ProcessResult> {
    let action = if on { "on" } else { "off" };
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, action])
        .timeout(3.minutes())
        .run()
        .await?;
    if result.successful() {
        record(site, on).await?;
    } else {
        follow_server(site).await?;
    }

    Ok(result)
}

/// Records whether the Site is in maintenance mode, as the server has it. Someone can also run
/// `artisan down` on the Commands page.
pub async fn follow_server(site: &mut Site) -> laravel::Result<()> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "status"])
        .timeout(30.seconds())
        .run()
        .await?;
    match result.output().trim() {
        "maintenance=yes" => record(site, true).await,
        "maintenance=no" => record(site, false).await,
        _ => Ok(()),
    }
}

async fn record(site: &mut Site, on: bool) -> laravel::Result<()> {
    if site.is_in_maintenance() == on {
        return Ok(());
    }
    update!(site {
        maintenance_at: on.then(laravel::now)
    })
    .await
}
