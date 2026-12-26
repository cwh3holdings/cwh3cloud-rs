//! Whether a Site already runs its branch's newest Build, so the Site page can turn **Deploy** off
//! when it would only install the same Build again.

use laravel::cache;
use laravel::prelude::*;

use crate::models::Site;
use crate::support::{console_update, github};

/// How long one answer from GitHub is reused, so a new Build turns **Deploy** on soon.
const CHECK_EVERY_MINUTES: i64 = 1;

/// Whether the newest Build of the Site's branch is the live one. `false` when that can't be told,
/// such as when GitHub can't be asked, so **Deploy** is only turned off when it has nothing to do.
pub async fn is_live(site: &Site) -> bool {
    if site.is_console() {
        return console_update::is_current(site).await;
    }
    if site.live_release.is_none() || !github::is_configured() {
        return false;
    }

    newest_commit(site)
        .await
        .inspect_err(|error| tracing::warn!(site = %site.name, %error, "couldn't read the Site's Builds from GitHub"))
        .ok()
        .flatten()
        .is_some_and(|commit| runs(site, &commit))
}

/// Forgets the Site's newest Build, so the next look asks GitHub again. Called whenever its live
/// Release changes, so an older answer isn't compared with a newer Build.
pub async fn forget(site: &Site) {
    if let Err(error) = cache::forget(&cache_key(site)).await {
        tracing::warn!(site = %site.name, %error, "couldn't forget the Site's newest Build");
    }
}

/// The 12-character commit of the newest Build from the Site's branch. A failed read isn't cached.
async fn newest_commit(site: &Site) -> laravel::Result<Option<String>> {
    let repository = site.repository.clone();
    let branch = site.branch.clone();
    cache::remember(&cache_key(site), CHECK_EVERY_MINUTES.minutes(), async move || {
        let build = github::Repository::connect(&repository)
            .await?
            .latest_build(github::BUILD_ASSET, &branch)
            .await?;
        Ok(build.map(|build| build.commit))
    })
    .await
}

fn cache_key(site: &Site) -> String {
    format!("newest-build:{}:{}", site.repository, site.branch)
}

/// Whether the live Release was built from `commit`. A Site added from the server has no recorded
/// commit until its next Deployment, but its Release is named `<time>-<commit>`.
fn runs(site: &Site, commit: &str) -> bool {
    match site.live_commit.as_deref() {
        Some(live) if !live.is_empty() => site.is_live_commit(commit),
        _ => site
            .live_release
            .as_deref()
            .and_then(|release| release.split_once('-'))
            .is_some_and(|(_, live)| live == commit),
    }
}
