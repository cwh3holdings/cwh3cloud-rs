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
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::services::GitHub;
use crate::models::oauth::base64_url;
use crate::support::aws::encode;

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
    /// When GitHub published it, as GitHub writes it (RFC 3339 in UTC, so it sorts as text).
    pub published_at: String,
}

/// How long after a push a Build that isn't there yet still counts as being made.
const BUILD_SECONDS: i64 = 15 * 60;

#[derive(Debug, Clone, PartialEq)]
pub enum BuildProgress {
    Running,
    /// Why it failed, in the workflow's words, and whether it left an update to merge.
    Failed {
        reason: String,
        has_update: bool,
    },
    /// Nothing was published in the time a Build takes.
    Missing,
}

/// Where the build workflow puts an update of packages with security holes, to merge into `branch`.
pub fn update_branch(branch: &str) -> String {
    format!("cwh3-security-updates/{branch}")
}

/// A branch as it goes in an address, with its slashes kept.
fn branch_path(branch: &str) -> String {
    branch.split('/').map(encode).collect::<Vec<_>>().join("/")
}

/// GitHub's page for adding a file, already filled in. The Console's own GitHub access is read-only,
/// so a person commits it.
pub fn new_file_url(repository: &str, branch: &str, path: &str, content: &str) -> String {
    format!(
        "https://github.com/{repository}/new/{}?filename={}&value={}",
        branch_path(branch),
        encode(path),
        encode(content)
    )
}

/// GitHub's page for a pull request that merges the update on [`update_branch`].
pub fn update_url(repository: &str, branch: &str) -> String {
    format!(
        "https://github.com/{repository}/compare/{}...{}?expand=1",
        branch_path(branch),
        branch_path(&update_branch(branch))
    )
}

/// The first line of the notes the build workflow leaves when it fails.
fn failure_reason(notes: &str) -> String {
    notes
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("GitHub shows which step failed and why.")
        .chars()
        .take(500)
        .collect()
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

/// A repository the Console reads Builds from: through the App with an installation token, or,
/// for a public repository, with no sign-in at all.
pub struct Repository {
    name: String,
    token: Option<String>,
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
            token: Some(access.token),
        })
    }

    /// A public repository, read with no App. GitHub allows 60 such requests an hour per server.
    pub fn public(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            token: None,
        }
    }

    /// The most recently published Build from `branch`. GitHub doesn't list releases by date, so
    /// sort them.
    pub async fn latest_build(&self, asset: &str, branch: &str) -> laravel::Result<Option<Build>> {
        Ok(self.builds(asset, branch).await?.pop())
    }

    /// The Builds from `branch` among the 100 newest releases, oldest first.
    pub async fn builds(&self, asset: &str, branch: &str) -> laravel::Result<Vec<Build>> {
        let releases: Vec<Release> = self
            .client()
            .get(format!("/repos/{}/releases", self.name))
            .query([("per_page", "100")])
            .await?
            .ensure_successful()?
            .json()?;

        Ok(builds(releases, asset, branch))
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

        Ok(builds(vec![release], asset, branch).pop())
    }

    /// How GitHub's build of the newest commit on `branch` is going, for a branch without a Build of it.
    pub async fn build_progress(&self, branch: &str) -> laravel::Result<BuildProgress> {
        #[derive(Deserialize)]
        struct Listed {
            sha: String,
            commit: Commit,
        }
        #[derive(Deserialize)]
        struct Commit {
            committer: Committer,
        }
        #[derive(Deserialize)]
        struct Committer {
            date: Timestamp,
        }

        let commits: Vec<Listed> = self
            .client()
            .get(format!("/repos/{}/commits", self.name))
            .query([("sha", branch), ("per_page", "1")])
            .await?
            .ensure_successful()?
            .json()?;
        let Some(newest) = commits.first() else {
            return Ok(BuildProgress::Missing);
        };
        let short = newest.sha.get(..12).unwrap_or(&newest.sha);
        let response = self
            .client()
            .get(format!("/repos/{}/releases/tags/build-failed-{short}", self.name))
            .await?;
        if response.status() != 404 {
            let release: Release = response.ensure_successful()?.json()?;
            let notes = release.body.unwrap_or_default();
            let update = format!("updates={}", update_branch(branch));
            return Ok(BuildProgress::Failed {
                has_update: notes.lines().any(|line| line.trim() == update),
                reason: failure_reason(&notes),
            });
        }
        let age = Timestamp::now().as_second() - newest.commit.committer.date.as_second();

        Ok(if age < BUILD_SECONDS {
            BuildProgress::Running
        } else {
            BuildProgress::Missing
        })
    }

    /// Downloads one of a Build's assets. GitHub answers with a redirect to a short-lived download
    /// link on another host, which the HTTP client follows without sending the token there.
    pub async fn download(&self, url: &str) -> laravel::Result<Vec<u8>> {
        let mut request = client::get(url);
        if let Some(token) = &self.token {
            request = request.token(token);
        }
        let response = request
            .header("user-agent", "cwh3-console")
            .header("accept", "application/octet-stream")
            .timeout(5.minutes())
            .await?
            .ensure_successful()?;

        Ok(response.bytes().to_vec())
    }

    /// A text file on `branch` or in a commit, or `None` when there is no such file or branch.
    pub async fn file(&self, path: &str, branch: &str) -> laravel::Result<Option<String>> {
        let response = self
            .authenticated(request("application/vnd.github.raw+json"))
            .get(format!("/repos/{}/contents/{path}", self.name))
            .query([("ref", branch)])
            .await?;
        if response.status() == 404 {
            return Ok(None);
        }

        Ok(Some(response.ensure_successful()?.text().to_string()))
    }

    fn client(&self) -> PendingRequest {
        self.authenticated(api())
    }

    fn authenticated(&self, request: PendingRequest) -> PendingRequest {
        match &self.token {
            Some(token) => request.token(token),
            None => request,
        }
    }
}

fn api() -> PendingRequest {
    request("application/vnd.github+json")
}

fn request(accept: &str) -> PendingRequest {
    client::base_url(API_URL)
        .header("user-agent", "cwh3-console")
        .header("accept", accept)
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

    signed_jwt(&settings.client_id, &pem).ok_or_else(unreadable)
}

/// A JSON Web Token for the App with this client ID, signed with `pem`. `None` when `pem` isn't an
/// RSA private key.
fn signed_jwt(client_id: &str, pem: &[u8]) -> Option<String> {
    let key = match PrivateKeyDer::from_pem_slice(pem).ok()? {
        PrivateKeyDer::Pkcs1(key) => RsaKeyPair::from_der(key.secret_pkcs1_der()),
        PrivateKeyDer::Pkcs8(key) => RsaKeyPair::from_pkcs8(key.secret_pkcs8_der()),
        _ => return None,
    }
    .ok()?;

    let now = Timestamp::now().as_second();
    let unsigned = format!(
        "{}.{}",
        base64_url(json!({ "typ": "JWT", "alg": "RS256" }).to_string().as_bytes()),
        base64_url(
            json!({ "iat": now - 60, "exp": now + 540, "iss": client_id })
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
    .ok()?;

    Some(format!("{unsigned}.{}", base64_url(&signature)))
}

/// Whether `pem` is a private key the Console can sign the App's tokens with.
pub fn is_usable_key(pem: &str) -> bool {
    signed_jwt("check", pem.as_bytes()).is_some()
}

/// The App the Console signs in as, as GitHub describes it.
#[derive(Debug, Deserialize)]
pub struct App {
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub owner: Option<Owner>,
}

#[derive(Debug, Deserialize)]
pub struct Owner {
    pub login: String,
}

/// The App the Console signs in as. Fails when the key is wrong or the App was deleted.
pub async fn app() -> laravel::Result<App> {
    Ok(as_app().await?.get("/app").await?.ensure_successful()?.json()?)
}

/// The most pages of 100 the Console reads from one list, so a huge account can't stall the page.
const MAX_PAGES: u32 = 10;

/// An account the App is installed on, and the repositories it can read there.
#[derive(Debug, Serialize, PartialEq)]
pub struct Installation {
    pub account: String,
    /// Where the account's owner chooses the App's repositories on GitHub.
    pub manage_url: String,
    /// Full names such as `example/demo`, sorted.
    pub repositories: Vec<String>,
}

/// Every account the App is installed on, with the repositories it can read there. Each list is
/// read with a token that can only read repository names.
pub async fn installations() -> laravel::Result<Vec<Installation>> {
    #[derive(Deserialize)]
    struct Found {
        id: u64,
        account: Option<Owner>,
        html_url: String,
    }
    #[derive(Deserialize)]
    struct AccessToken {
        token: String,
    }
    #[derive(Deserialize)]
    struct Listed {
        repositories: Vec<Named>,
    }
    #[derive(Deserialize)]
    struct Named {
        full_name: String,
    }

    let mut found: Vec<Found> = Vec::new();
    for page in 1..=MAX_PAGES {
        let batch: Vec<Found> = as_app()
            .await?
            .get("/app/installations")
            .query([("per_page", 100), ("page", page)])
            .await?
            .ensure_successful()?
            .json()?;
        let is_last = batch.len() < 100;
        found.extend(batch);
        if is_last {
            break;
        }
    }

    let mut installations = Vec::new();
    for installation in found {
        let access: AccessToken = as_app()
            .await?
            .post(format!("/app/installations/{}/access_tokens", installation.id))
            .json(json!({ "permissions": { "metadata": "read" } }))
            .await?
            .ensure_successful()?
            .json()?;

        let mut repositories = Vec::new();
        for page in 1..=MAX_PAGES {
            let listed: Listed = api()
                .token(&access.token)
                .get("/installation/repositories")
                .query([("per_page", 100), ("page", page)])
                .await?
                .ensure_successful()?
                .json()?;
            let is_last = listed.repositories.len() < 100;
            repositories.extend(listed.repositories.into_iter().map(|repository| repository.full_name));
            if is_last {
                break;
            }
        }
        repositories.sort_by_key(|name| name.to_lowercase());

        installations.push(Installation {
            account: installation.account.map(|owner| owner.login).unwrap_or_default(),
            manage_url: installation.html_url,
            repositories,
        });
    }
    installations.sort_by_key(|installation| installation.account.to_lowercase());

    Ok(installations)
}

/// What GitHub says about an account name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Organization,
    User,
    /// GitHub has no account by that name.
    Missing,
    /// GitHub couldn't be asked just now, or gave an answer the Console doesn't understand.
    Unchecked,
}

#[derive(Deserialize)]
struct Account {
    #[serde(rename = "type")]
    kind: String,
}

/// Whether a login is an organization or a person, from GitHub's public profile. Needs no App,
/// so it works before one exists.
pub async fn account_kind(login: &str) -> AccountKind {
    let Ok(response) = api().get(format!("/users/{login}")).await else {
        return AccountKind::Unchecked;
    };
    if response.status() == 404 {
        return AccountKind::Missing;
    }
    let account: Option<Account> = response
        .ensure_successful()
        .ok()
        .and_then(|response| response.json().ok());
    match account.as_ref().map(|account| account.kind.as_str()) {
        Some("Organization") => AccountKind::Organization,
        Some("User") => AccountKind::User,
        _ => AccountKind::Unchecked,
    }
}

/// An App GitHub just registered from the Console's manifest, with its private key and webhook
/// secret. GitHub hands these over only once.
#[derive(Deserialize)]
pub struct RegisteredApp {
    pub id: u64,
    pub slug: String,
    pub client_id: String,
    pub pem: String,
    #[serde(default)]
    pub webhook_secret: Option<String>,
    #[serde(default)]
    pub owner: Option<Owner>,
}

/// Swaps the one-time code GitHub sends back after registering an App from a manifest for the
/// App's client ID, private key and webhook secret. The code works once, within an hour.
pub async fn register_from_manifest(code: &str) -> laravel::Result<RegisteredApp> {
    Ok(api()
        .post(format!("/app-manifests/{code}/conversions"))
        .json(json!({}))
        .await?
        .ensure_successful()?
        .json()?)
}

/// Sets the secret GitHub signs the App's webhook deliveries with, signing in with the App's own
/// new key. Used when GitHub didn't make a secret while registering the App.
pub async fn set_webhook_secret(client_id: &str, pem: &str, secret: &str) -> laravel::Result<()> {
    let token = signed_jwt(client_id, pem.as_bytes())
        .ok_or_else(|| laravel::Error::msg("The new App's private key can't be read."))?;
    api()
        .token(&token)
        .patch("/app/hook/config")
        .json(json!({ "secret": secret, "content_type": "json" }))
        .await?
        .ensure_successful()?;

    Ok(())
}

/// Moves the App's webhook to `url`. Its secret stays as it is.
pub async fn set_webhook_url(url: &str) -> laravel::Result<()> {
    as_app()
        .await?
        .patch("/app/hook/config")
        .json(json!({ "url": url }))
        .await?
        .ensure_successful()?;

    Ok(())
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

/// The Builds among `releases` from `branch` with both assets, oldest first.
fn builds(releases: Vec<Release>, asset_name: &str, branch: &str) -> Vec<Build> {
    let mut builds: Vec<Build> = releases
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
                published_at,
            };
            is_build_tag.then_some(build)
        })
        .collect();
    builds.sort_by(|a, b| a.published_at.cmp(&b.published_at));
    builds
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

    fn newest(releases: Vec<Release>, asset_name: &str, branch: &str) -> Option<Build> {
        builds(releases, asset_name, branch).pop()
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
