//! Reads a Site's Builds from its GitHub releases, through the Console's GitHub App.
//!
//! The App only needs to read repository contents, which includes releases. Each repository is
//! read with a short-lived installation token limited to that one repository and to reading its
//! contents, so the Console can deploy from private repositories too.
//!
//! The build workflow writes a `branch=<name>` line into each release's notes for every branch the
//! commit was built from, and a Site only deploys Builds from its own branch. Releases from before
//! those lines were built only from `main`, so a release without one counts as `main`.

use laravel::http::client::{self, PendingRequest};
use laravel::prelude::*;
use laravel::time::Timestamp;
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use rustls_pki_types::PrivateKeyDer;
use rustls_pki_types::pem::PemObject;
use serde::Deserialize;
use serde_json::json;

use crate::config::services::GitHub;
use crate::models::oauth::base64_url;

const API_URL: &str = "https://api.github.com";

/// The asset the Site template's build workflow attaches to each `build-<commit>` release.
pub const BUILD_ASSET: &str = "site-build.tar.gz";

/// The asset the Console's own build workflow attaches instead.
pub const CONSOLE_BUILD_ASSET: &str = "console-build.tar.gz";

#[derive(Debug, Clone, PartialEq)]
pub struct Build {
    pub tag: String,
    /// The 12-character commit the tag names.
    pub commit: String,
    /// The API addresses of the Build's two assets, read with the installation token.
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
    url: String,
}

/// Whether the GitHub App's client ID and private key are set in the Console's `.env`.
pub fn is_configured() -> bool {
    settings().is_some()
}

/// The secret GitHub signs each webhook delivery with, if one is set.
pub fn webhook_secret() -> Option<String> {
    laravel::config()
        .section::<GitHub>()
        .webhook_secret
        .clone()
        .filter(|secret| !secret.is_empty())
}

/// Whether the App is installed on the repository, so the Console can read it.
pub async fn can_read(repository: &str) -> laravel::Result<bool> {
    let response = as_app().await?.get(format!("/repos/{repository}/installation")).await?;
    if response.status() == 404 {
        return Ok(false);
    }
    response.ensure_successful()?;

    Ok(true)
}

/// The page on GitHub where the App is installed or given more repositories.
pub async fn install_url() -> laravel::Result<String> {
    #[derive(Deserialize)]
    struct App {
        html_url: String,
    }
    let app: App = as_app().await?.get("/app").await?.ensure_successful()?.json()?;

    Ok(format!("{}/installations/new", app.html_url))
}

/// A repository the App is installed on, read with an installation token.
pub struct Repository {
    name: String,
    token: String,
}

impl Repository {
    /// Swaps the App's token for one limited to this repository and to reading its contents.
    pub async fn connect(name: &str) -> laravel::Result<Self> {
        #[derive(Deserialize)]
        struct Installation {
            id: u64,
        }
        #[derive(Deserialize)]
        struct AccessToken {
            token: String,
        }

        let installation: Installation = as_app()
            .await?
            .get(format!("/repos/{name}/installation"))
            .await?
            .ensure_successful()?
            .json()?;
        let short_name = name.split_once('/').map_or(name, |(_, short_name)| short_name);
        let access: AccessToken = as_app()
            .await?
            .post(format!("/app/installations/{}/access_tokens", installation.id))
            .json(json!({
                "repositories": [short_name],
                "permissions": { "contents": "read" },
            }))
            .await?
            .ensure_successful()?
            .json()?;

        Ok(Self {
            name: name.to_owned(),
            token: access.token,
        })
    }

    /// The most recently published Build from `branch`. GitHub doesn't list releases by date, so
    /// sort them.
    pub async fn latest_build(&self, asset: &str, branch: &str) -> laravel::Result<Option<Build>> {
        let releases: Vec<Release> = self
            .client()
            .get(format!("/repos/{}/releases", self.name))
            .query([("per_page", "100")])
            .await?
            .ensure_successful()?
            .json()?;

        Ok(newest(releases, asset, branch))
    }

    /// The Build of `commit` from `branch`, once GitHub Actions has published it.
    pub async fn build_of(&self, commit: &str, asset: &str, branch: &str) -> laravel::Result<Option<Build>> {
        let Some(short) = commit.get(..12) else {
            return Ok(None);
        };
        let response = self
            .client()
            .get(format!("/repos/{}/releases/tags/build-{short}", self.name))
            .await?;
        if response.status() == 404 {
            return Ok(None);
        }
        let release: Release = response.ensure_successful()?.json()?;

        Ok(newest(vec![release], asset, branch))
    }

    /// Downloads one of a Build's assets. GitHub answers with a redirect to a short-lived download
    /// link on another host, which the HTTP client follows without sending the token there.
    pub async fn download(&self, url: &str) -> laravel::Result<Vec<u8>> {
        let response = client::get(url)
            .token(&self.token)
            .header("user-agent", "cwh3-console")
            .header("accept", "application/octet-stream")
            .timeout(5.minutes())
            .await?
            .ensure_successful()?;

        Ok(response.bytes().to_vec())
    }

    fn client(&self) -> PendingRequest {
        api().token(&self.token)
    }
}

fn api() -> PendingRequest {
    client::base_url(API_URL)
        .header("user-agent", "cwh3-console")
        .header("accept", "application/vnd.github+json")
        .timeout(30.seconds())
}

/// An API client authenticated as the App itself.
async fn as_app() -> laravel::Result<PendingRequest> {
    Ok(api().token(&jwt().await?))
}

struct Settings {
    client_id: String,
    private_key_path: String,
}

fn settings() -> Option<Settings> {
    let config = laravel::config();
    let github = config.section::<GitHub>();
    let filled = |value: &Option<String>| value.clone().filter(|value| !value.is_empty());

    Some(Settings {
        client_id: filled(&github.client_id)?,
        private_key_path: filled(&github.private_key_path)?,
    })
}

/// A JSON Web Token signed with the App's private key (RS256), valid for nine minutes. GitHub
/// allows at most ten, and recommends backdating "issued at" by a minute in case the clocks differ.
async fn jwt() -> laravel::Result<String> {
    let settings = settings().ok_or_else(|| {
        laravel::Error::msg(
            "The GitHub App is not set up: GITHUB_APP_CLIENT_ID and GITHUB_APP_PRIVATE_KEY_PATH must be set in .env.",
        )
    })?;
    let unreadable = || {
        laravel::Error::msg(format!(
            "Can't read the GitHub App's private key at {}.",
            settings.private_key_path
        ))
    };
    let pem = tokio::fs::read(&settings.private_key_path)
        .await
        .map_err(|_| unreadable())?;
    let key = match PrivateKeyDer::from_pem_slice(&pem).map_err(|_| unreadable())? {
        PrivateKeyDer::Pkcs1(key) => RsaKeyPair::from_der(key.secret_pkcs1_der()),
        PrivateKeyDer::Pkcs8(key) => RsaKeyPair::from_pkcs8(key.secret_pkcs8_der()),
        _ => return Err(unreadable()),
    }
    .map_err(|_| unreadable())?;

    let now = Timestamp::now().as_second();
    let unsigned = format!(
        "{}.{}",
        base64_url(json!({ "typ": "JWT", "alg": "RS256" }).to_string().as_bytes()),
        base64_url(
            json!({ "iat": now - 60, "exp": now + 540, "iss": settings.client_id })
                .to_string()
                .as_bytes()
        ),
    );
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        unsigned.as_bytes(),
        &mut signature,
    )
    .map_err(|_| laravel::Error::msg("Couldn't sign the GitHub App's token."))?;

    Ok(format!("{unsigned}.{}", base64_url(&signature)))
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
                    .map(|asset| asset.url.clone())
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
                    url: format!("https://example.com/{tag}/{name}"),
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
