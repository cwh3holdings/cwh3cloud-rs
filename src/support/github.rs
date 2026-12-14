//! Reads a Site's Builds from its GitHub releases. Public repositories need no token.
//!
//! The build workflow writes a `branch=<name>` line into each release's notes for every branch the
//! commit was built from, and a Site only deploys Builds from its own branch. Releases from before
//! those lines were built only from `main`, so a release without one counts as `main`.

use laravel::cache;
use laravel::http::client;
use laravel::prelude::*;
use serde::Deserialize;

/// The asset the Site template's build workflow attaches to each `build-<commit>` release.
pub const BUILD_ASSET: &str = "site-build.tar.gz";

/// The asset the Console's own build workflow attaches instead.
pub const CONSOLE_BUILD_ASSET: &str = "console-build.tar.gz";

#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub tag: String,
    /// The 12-character commit the tag names.
    pub commit: String,
    pub archive_url: String,
    pub checksum_url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// The most recently published Build from `branch`. GitHub doesn't list releases by date, so sort them.
pub async fn latest_build(repository: &str, asset: &str, branch: &str) -> laravel::Result<Option<Build>> {
    let releases: Vec<Release> = client::get(format!("https://api.github.com/repos/{repository}/releases"))
        .query([("per_page", "100")])
        .header("user-agent", "cwh3-console")
        .header("accept", "application/vnd.github+json")
        .await?
        .ensure_successful()?
        .json()?;

    Ok(newest(releases, asset, branch))
}

/// The most recently published Build from `branch`, if the repository's releases changed since the
/// last call for that branch.
/// GitHub doesn't count a `304 Not Modified` against the hourly limit for requests without a
/// token, so this can run every minute.
pub async fn new_build(repository: &str, asset: &str, branch: &str) -> laravel::Result<Option<Build>> {
    let etag_key = etag_key(repository, branch);
    let etag: Option<String> = cache::get(&etag_key).await?;

    let mut request = client::get(format!("https://api.github.com/repos/{repository}/releases"))
        .query([("per_page", "100")])
        .header("user-agent", "cwh3-console")
        .header("accept", "application/vnd.github+json");
    if let Some(etag) = &etag {
        request = request.header("if-none-match", etag);
    }
    let response = request.await?;
    if response.status() == 304 {
        return Ok(None);
    }
    let response = response.ensure_successful()?;
    if let Some(etag) = response.header("etag") {
        cache::put(&etag_key, etag.to_owned(), 1.day()).await?;
    }

    Ok(newest(response.json()?, asset, branch))
}

/// Makes the next `new_build` read the releases again, for a Build that couldn't be handled yet.
pub async fn check_again(repository: &str, branch: &str) -> laravel::Result<()> {
    cache::forget(&etag_key(repository, branch)).await?;
    Ok(())
}

fn etag_key(repository: &str, branch: &str) -> String {
    format!("github:releases:{repository}:{branch}:etag")
}

/// The branches a release was built from, from the `branch=` lines in its notes.
fn branches(body: Option<&str>) -> Vec<&str> {
    let branches: Vec<&str> = body
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("branch="))
        .filter(|branch| !branch.is_empty())
        .collect();
    if branches.is_empty() { vec!["main"] } else { branches }
}

fn newest(releases: Vec<Release>, asset_name: &str, branch: &str) -> Option<Build> {
    releases
        .into_iter()
        .filter(|release| branches(release.body.as_deref()).contains(&branch))
        .filter_map(|release| {
            let commit = release.tag_name.strip_prefix("build-")?;
            let is_build_tag = commit.len() == 12 && commit.bytes().all(|byte| byte.is_ascii_hexdigit());
            let published_at = release.published_at.clone()?;
            let asset = |name: &str| {
                release
                    .assets
                    .iter()
                    .find(|asset| asset.name == name)
                    .map(|asset| asset.browser_download_url.clone())
            };
            let build = Build {
                commit: commit.to_owned(),
                archive_url: asset(asset_name)?,
                checksum_url: asset(&format!("{asset_name}.sha256"))?,
                tag: release.tag_name.clone(),
            };
            is_build_tag.then_some((published_at, build))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, build)| build)
}

/// Reads the hex digest from a `sha256sum` line like `abc123…  site-build.tar.gz`.
pub fn parse_checksum(text: &str) -> Option<String> {
    let digest = text.split_whitespace().next()?.to_ascii_lowercase();
    (digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, published_at: &str) -> Release {
        Release {
            tag_name: tag.to_owned(),
            published_at: Some(published_at.to_owned()),
            body: None,
            assets: [BUILD_ASSET.to_owned(), format!("{BUILD_ASSET}.sha256")]
                .into_iter()
                .map(|name| Asset {
                    browser_download_url: format!("https://example.com/{tag}/{name}"),
                    name,
                })
                .collect(),
        }
    }

    #[test]
    fn picks_the_most_recently_published_build() {
        let build = newest(
            vec![
                release("build-aaaaaaaaaaaa", "2026-12-12T07:00:00Z"),
                release("build-bbbbbbbbbbbb", "2026-12-12T09:00:00Z"),
                release("v1.0.0", "2026-12-12T10:00:00Z"),
            ],
            BUILD_ASSET,
            "main",
        )
        .unwrap();

        assert_eq!(build.tag, "build-bbbbbbbbbbbb");
        assert_eq!(build.commit, "bbbbbbbbbbbb");
    }

    #[test]
    fn only_picks_builds_from_the_sites_branch() {
        let on = |tag: &str, at: &str, body: &str| Release {
            body: Some(body.to_owned()),
            ..release(tag, at)
        };
        let releases = || {
            vec![
                release("build-aaaaaaaaaaaa", "2026-12-12T07:00:00Z"),
                on(
                    "build-bbbbbbbbbbbb",
                    "2026-12-12T08:00:00Z",
                    "Built from b.\n\nbranch=main\n",
                ),
                on(
                    "build-cccccccccccc",
                    "2026-12-12T09:00:00Z",
                    "Built from c.\n\nbranch=staging\n",
                ),
                on(
                    "build-dddddddddddd",
                    "2026-12-12T10:00:00Z",
                    "branch=feature/new-home\nbranch=staging",
                ),
            ]
        };

        let tag = |branch: &str| newest(releases(), BUILD_ASSET, branch).map(|build| build.tag);
        assert_eq!(tag("main").as_deref(), Some("build-bbbbbbbbbbbb"));
        assert_eq!(tag("staging").as_deref(), Some("build-dddddddddddd"));
        assert_eq!(tag("feature/new-home").as_deref(), Some("build-dddddddddddd"));
        assert_eq!(tag("release"), None);
    }

    #[test]
    fn a_release_without_branch_lines_counts_as_main() {
        assert_eq!(branches(None), vec!["main"]);
        assert_eq!(branches(Some("Built from abc.")), vec!["main"]);
        assert_eq!(branches(Some("branch=main\r\nbranch=dev")), vec!["main", "dev"]);
    }

    #[test]
    fn reads_sha256sum_output() {
        let digest = "a".repeat(64);
        assert_eq!(parse_checksum(&format!("{digest}  site-build.tar.gz\n")), Some(digest));
        assert_eq!(parse_checksum("not a digest"), None);
    }
}
