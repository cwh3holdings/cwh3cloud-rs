//! Whether a newer Console Build than the live one is published, so the Dashboard can offer
//! **Update now** without a GitHub App: the Console's repository is public, so its releases can be
//! read with no sign-in. The answer is cached, and nothing asks GitHub unless someone opens the
//! Dashboard.

use laravel::cache;
use laravel::prelude::*;
use serde::Serialize;

use laravel::time::Timestamp;

use crate::models::{Deployment, DeploymentKind, DeploymentStatus, Site};
use crate::support::github;

/// Where the newest Build's tag is cached.
pub const CACHE_KEY: &str = "console:newest-build";

/// How long one answer from GitHub is reused. GitHub allows 60 requests an hour without a sign-in.
pub const CHECK_EVERY_MINUTES: i64 = 15;

/// A newer Console Build than the live one.
#[derive(Debug, Serialize, PartialEq)]
pub struct ConsoleUpdate {
    pub build: String,
}

/// The newer Console Build, if one is published on the Console's branch. `None` when the Console
/// is up to date, isn't registered, or GitHub can't be asked just now.
pub async fn available() -> laravel::Result<Option<ConsoleUpdate>> {
    let Some(console) = Site::first_where(Site::name.eq(Site::CONSOLE)).await? else {
        return Ok(None);
    };
    let Some(live) = console.live_release.clone() else {
        return Ok(None);
    };
    let Some(newest) = newest_build(&console.repository, &console.branch).await else {
        return Ok(None);
    };

    Ok((newest != live).then_some(ConsoleUpdate { build: newest }))
}

/// The newest published Console Build on `branch`, read at most once every
/// [`CHECK_EVERY_MINUTES`]. A failed read isn't cached, so the next page load asks again.
async fn newest_build(repository: &str, branch: &str) -> Option<String> {
    let repository = repository.to_owned();
    let branch = branch.to_owned();
    let newest: laravel::Result<Option<String>> =
        cache::remember(CACHE_KEY, CHECK_EVERY_MINUTES.minutes(), async move || {
            let build = github::Repository::public(&repository)
                .latest_build(github::CONSOLE_BUILD_ASSET, &branch)
                .await?;
            Ok(build.map(|build| build.tag))
        })
        .await;

    newest
        .inspect_err(|error| tracing::warn!(%error, "couldn't read the newest Console Build from GitHub"))
        .ok()
        .flatten()
}

/// How long the Dashboard keeps showing how a finished update went.
pub const SHOW_FINISHED_MINUTES: i64 = 10;

/// The Console's newest update, while it runs and for a few minutes after it finishes, so the
/// Dashboard can show how it's going where **Update now** was pressed.
#[derive(Debug, Serialize, PartialEq)]
pub struct UpdateProgress {
    pub status: DeploymentStatus,
    pub build: Option<String>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
}

/// The Console's newest Deploy, if it's queued, running or finished in the last
/// [`SHOW_FINISHED_MINUTES`].
pub async fn progress() -> laravel::Result<Option<UpdateProgress>> {
    let Some(console) = Site::first_where(Site::name.eq(Site::CONSOLE)).await? else {
        return Ok(None);
    };
    let newest = Deployment::query()
        .filter(Deployment::site_id.eq(console.id))
        .filter(Deployment::kind.eq(DeploymentKind::Deploy))
        .order_by(Deployment::id.desc())
        .first()
        .await?;
    let Some(deployment) = newest else {
        return Ok(None);
    };
    let is_recent = match deployment.status {
        DeploymentStatus::Queued | DeploymentStatus::Running => true,
        DeploymentStatus::Succeeded | DeploymentStatus::Failed => deployment.finished_at.is_some_and(|finished_at| {
            finished_at.as_second() >= Timestamp::now().as_second() - SHOW_FINISHED_MINUTES * 60
        }),
    };

    Ok(is_recent.then_some(UpdateProgress {
        status: deployment.status,
        build: deployment.build_tag,
        started_at: deployment.started_at,
        finished_at: deployment.finished_at,
    }))
}
