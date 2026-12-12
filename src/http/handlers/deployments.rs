use laravel::model::create;
use laravel::prelude::*;
use serde::Deserialize;

use super::sites;
use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentStatus, Site};

/// Queues a Deploy of the newest Build. The Console worker runs it.
pub async fn store(site: Site, session: Session) -> laravel::Result<Redirect> {
    queue(&site, &session, DeploymentKind::Deploy, None).await?;

    Ok(redirect!(sites::show, &site))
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
    let is_busy = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
        .exists()
        .await?;
    if is_busy {
        session.flash("status", "A Deployment is already running for this Site.".to_owned());
        return Ok(());
    }

    let deployment = create!(Deployment {
        site_id: site.id,
        kind: kind,
        status: DeploymentStatus::Queued,
        release: release,
    })
    .await?;
    RunDeployment { deployment }.dispatch().await?;

    Ok(())
}
