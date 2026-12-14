mod create_user;
mod register_console;

use laravel::schedule::{self, Schedule};

use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentTrigger, Site};
use crate::support::github;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.use_cache("database");
    schedule
        .call(deploy_new_builds)
        .name("deploy-new-builds")
        .every_minute()
        .without_overlapping();
}

/// Deploys each new Build of the Sites that have auto-deploy on. A Build that was deployed
/// before, even if that Deployment failed, or that is already live isn't deployed again by itself.
pub async fn deploy_new_builds() -> laravel::Result<()> {
    let sites = Site::query().filter(Site::auto_deploy.eq(true)).get().await?;
    for mut site in sites {
        site.sync_console_release().await?;
        let asset = if site.is_console() {
            github::CONSOLE_BUILD_ASSET
        } else {
            github::BUILD_ASSET
        };
        let build = match github::new_build(&site.repository, asset, &site.branch).await {
            Ok(Some(build)) => build,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(site = %site.name, %error, "Couldn't check GitHub for a new Build");
                continue;
            }
        };
        if site.is_live_commit(&build.commit) {
            continue;
        }
        let already_deployed = Deployment::query()
            .filter(Deployment::site_id.eq(site.id))
            .filter(Deployment::build_tag.eq(&build.tag))
            .exists()
            .await?;
        if !already_deployed
            && RunDeployment::queue(&site, DeploymentKind::Deploy, DeploymentTrigger::Push, None)
                .await?
                .is_none()
        {
            // Another Deployment is running: look again next minute.
            github::check_again(&site.repository, &site.branch).await?;
        }
    }

    Ok(())
}
