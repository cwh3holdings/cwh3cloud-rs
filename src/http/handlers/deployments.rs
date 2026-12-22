use laravel::prelude::*;
use serde::Deserialize;

use super::{dashboard, sites};
use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, Site};
use crate::support::console_update;

/// Queues a Deploy of the newest Build. The queue worker runs it.
pub async fn store(site: Site, session: Session) -> laravel::Result<Redirect> {
    queue(&site, &session, DeploymentKind::Deploy, None).await?;

    Ok(redirect!(sites::show, &site))
}

/// Queues a Deploy of the Console's newest Build from the Dashboard's **Update now**, and stays on
/// the Dashboard, which shows how the update goes.
pub async fn update_console(session: Session) -> laravel::Result<Redirect> {
    match Site::first_where(Site::name.eq(Site::CONSOLE)).await? {
        Some(mut console) => {
            console.sync_console_release().await?;
            if console_update::is_current(&console).await {
                session.flash("status", "The Console already runs the newest Build.".to_owned());
            } else {
                queue(&console, &session, DeploymentKind::Deploy, None).await?;
            }
        }
        None => session.flash(
            "status",
            "The Console isn't registered as a Site, so it can't be updated from here.".to_owned(),
        ),
    }

    Ok(redirect!(dashboard::show))
}

/// How the Console's newest update is going, for the Dashboard to check while it runs. A plain
/// request, so the Dashboard can keep asking while the Console restarts.
pub async fn console_update_status() -> laravel::Result<Response> {
    let progress = console_update::progress().await?;
    let status = progress.map(|progress| progress.status);

    Ok(
        serde_json::to_string(&serde_json::json!({ "status": status }))?
            .with_header("content-type", "application/json"),
    )
}

#[derive(Deserialize)]
pub struct RevertParams {
    deployment: u64,
}

/// Queues a Revert to the Release an earlier Deployment made live.
pub async fn revert(site: Site, session: Session, Params(params): Params<RevertParams>) -> laravel::Result<Redirect> {
    let earlier = Deployment::query()
        .filter(Deployment::id.eq(params.deployment))
        .filter(Deployment::site_id.eq(site.id))
        .filter(Deployment::status.eq(DeploymentStatus::Succeeded))
        .first()
        .await?;
    let release = earlier.and_then(|deployment| deployment.release);

    match release {
        Some(release) if site.live_release.as_deref() != Some(release.as_str()) => {
            queue(&site, &session, DeploymentKind::Revert, Some(release)).await?;
        }
        _ => session.flash("status", "That Release can't be reverted to.".to_owned()),
    }

    Ok(redirect!(sites::show, &site))
}

async fn queue(site: &Site, session: &Session, kind: DeploymentKind, release: Option<String>) -> laravel::Result<()> {
    if !site.can_be_deployed() {
        session.flash("status", "The Console can't deploy PHP Sites yet.".to_owned());
        return Ok(());
    }
    if RunDeployment::queue(site, kind, DeploymentTrigger::Manual, release)
        .await?
        .is_none()
    {
        session.flash("status", "A Deployment is already running for this Site.".to_owned());
    }

    Ok(())
}
