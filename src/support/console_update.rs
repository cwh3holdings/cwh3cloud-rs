//! Whether a newer Console Build than the live one is published, so the Dashboard can offer
//! **Update now** without a GitHub App: the Console's repository is public, so its releases can be
//! read with no sign-in. The answer is cached, and nothing asks GitHub unless someone opens the
//! Dashboard.

use laravel::cache;
use laravel::prelude::*;
use serde::Serialize;

use crate::models::Site;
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
