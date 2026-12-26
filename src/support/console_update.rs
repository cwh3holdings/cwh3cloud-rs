//! Whether a newer Console Build than the live one is published, so the Dashboard can offer
//! **Update now** without a GitHub App: the Console's repository is public, so its releases can be
//! read with no sign-in. The answer is cached, and nothing asks GitHub unless someone opens the
//! Dashboard or the Console's Site page.

use laravel::cache;
use laravel::prelude::*;
use serde::Serialize;

use laravel::time::Timestamp;

use crate::models::{Deployment, DeploymentKind, DeploymentStatus, Site};
use crate::support::github;

/// Where the Console's branch's Builds are cached, oldest first.
pub const CACHE_KEY: &str = "console:newest-build";

/// How long one answer from GitHub is reused. GitHub allows 60 requests an hour without a sign-in.
pub const CHECK_EVERY_MINUTES: i64 = 5;

/// A newer Console Build than the live one.
#[derive(Debug, Serialize, PartialEq)]
pub struct ConsoleUpdate {
    pub build: String,
    /// Whether the Console installs each new Build from its branch by itself after a push, so the
    /// Dashboard can say so beside **Update now**.
    pub auto_deploy: bool,
    pub branch: String,
}

/// The newer Console Build, if one is published on the Console's branch. `None` when the Console
/// is up to date, isn't registered, or GitHub can't be asked just now.
///
/// Only a Build published after the live one is offered. A Build that merely differs could be an
/// older one, and **Update now** would then move the Console back. When the live Build isn't among
/// the Builds GitHub listed, whether it is older can't be told, so nothing is offered.
pub async fn available() -> laravel::Result<Option<ConsoleUpdate>> {
    let Some(console) = Site::first_where(Site::name.eq(Site::CONSOLE)).await? else {
        return Ok(None);
    };
    let Some(live) = console.live_release.clone() else {
        return Ok(None);
    };
    let Some(builds) = builds(&console.repository, &console.branch).await else {
        return Ok(None);
    };

    Ok(newer_than(&builds, &live).map(|build| ConsoleUpdate {
        build,
        auto_deploy: console.auto_deploy,
        branch: console.branch.clone(),
    }))
}

/// Whether the live Console Build is the newest one GitHub lists, so **Update now** and **Deploy** have
/// nothing to install. `false` when that can't be told, such as when GitHub can't be asked.
pub async fn is_current(console: &Site) -> bool {
    let Some(live) = console.live_release.as_deref() else {
        return false;
    };
    let Some(builds) = builds(&console.repository, &console.branch).await else {
        return false;
    };
    builds.last().is_some_and(|newest| newest == live)
}

/// The newest of `builds` (oldest first), when `live` is among them and was published before it.
fn newer_than(builds: &[String], live: &str) -> Option<String> {
    let live_at = builds.iter().position(|tag| tag == live)?;
    let newest = builds.len().checked_sub(1)?;
    (live_at < newest).then(|| builds[newest].clone())
}

/// Forgets the cached Builds, so the next Dashboard view asks GitHub again. Called whenever the
/// Console's live Build changes, so a cached answer never outlives the Build it was compared with.
pub async fn forget() {
    if let Err(error) = cache::forget(CACHE_KEY).await {
        tracing::warn!(%error, "couldn't forget the cached Console Builds");
    }
}

/// The tags of the published Console Builds on `branch`, oldest first, read at most once every
/// [`CHECK_EVERY_MINUTES`]. A failed read isn't cached, so the next page load asks again.
async fn builds(repository: &str, branch: &str) -> Option<Vec<String>> {
    let repository = repository.to_owned();
    let branch = branch.to_owned();
    let builds: laravel::Result<Vec<String>> =
        cache::remember(CACHE_KEY, CHECK_EVERY_MINUTES.minutes(), async move || {
            let builds = github::Repository::public(&repository)
                .builds(github::CONSOLE_BUILD_ASSET, &branch)
                .await?;
            Ok(builds.into_iter().map(|build| build.tag).collect())
        })
        .await;

    builds
        .inspect_err(|error| tracing::warn!(%error, "couldn't read the Console Builds from GitHub"))
        .ok()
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

#[cfg(test)]
mod tests {
    use super::newer_than;

    fn tags(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn only_a_build_published_after_the_live_one_is_offered() {
        let builds = tags(&["build-aaaaaaaaaaaa", "build-bbbbbbbbbbbb", "build-cccccccccccc"]);

        assert_eq!(
            newer_than(&builds, "build-aaaaaaaaaaaa").as_deref(),
            Some("build-cccccccccccc")
        );
        assert_eq!(newer_than(&builds, "build-cccccccccccc"), None);
        assert_eq!(newer_than(&builds, "build-dddddddddddd"), None);
        assert_eq!(newer_than(&[], "build-aaaaaaaaaaaa"), None);
    }
}
