use std::collections::BTreeMap;

use laravel::crypt::Encrypted;
use laravel::db::Json;
use laravel::model::{Faker, IntoCreate, create, factory, model, update};
use laravel::time::Timestamp;

use crate::support::package_check::PackageCheck;

/// What a Site runs. It is read from the Site's repository when the Site is created
/// (`support::site_kind`) and never changes. The Shared Server's
/// scripts keep it too, as `SITE_KIND` (`server/lib/cwh3-site.sh`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, laravel::prelude::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SiteKind {
    /// A Laravel Rust app: one binary.
    #[default]
    Rust,
    /// A Laravel PHP app, in a PHP-FPM service of its own.
    Php,
}

/// Where setting a Site up stands: DNS, `cwh3-site-create`, then its first Deployment.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize, laravel::prelude::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SetupStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
}

/// What the Site's setup did about one Domain's DNS record.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DnsNote {
    pub outcome: DnsOutcome,
    /// Route 53's reason, or the record that is in the way.
    pub reason: Option<String>,
    pub at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsOutcome {
    /// The Console added the record in Route 53.
    Added,
    /// Route 53 already pointed the Domain here.
    AlreadyThere,
    /// Another record for the Domain points somewhere else, and the Console never changes one.
    InUse,
    /// The Console has no AWS key.
    NoKey,
    /// None of the account's hosted zones holds the Domain.
    NoZone,
    /// Route 53 couldn't be reached or refused.
    Failed,
}

/// A Laravel app hosted on the Shared Server, with its own user, database and port.
#[model(route_key = "name")]
pub struct Site {
    pub id: u64,
    pub name: String,
    #[default]
    pub kind: SiteKind,
    /// The GitHub repository it builds from, as `owner/name`.
    pub repository: String,
    #[default]
    pub branch: String,
    /// Its main Domain.
    pub domain: String,
    /// More Domains that serve the Site.
    #[default]
    pub aliases: Json<Vec<String>>,
    /// Domains that redirect to the main Domain, keeping the path.
    #[default]
    pub redirect_domains: Json<Vec<String>>,
    /// The main Domain before it was changed, until the Site's setup has moved `APP_URL` in its
    /// `.env` from it to the new one.
    pub replaced_domain: Option<String>,
    pub port: i32,
    #[default]
    pub auto_deploy: bool,
    pub live_release: Option<String>,
    pub live_commit: Option<String>,
    pub deployed_at: Option<Timestamp>,
    /// Since when the Site has been offline: its app is stopped and visitors see a short note.
    /// `None` while it is online.
    pub offline_at: Option<Timestamp>,
    /// Since when visitors have seen a maintenance page while the app runs. `None` while it is off.
    pub maintenance_at: Option<Timestamp>,
    /// The Console the Site is moving here from, while what is here is a trial copy. The real Site
    /// still runs there, and its DNS and what it has in AWS belong to it.
    pub moving_from: Option<String>,
    /// Where setting the Site up stands. `None` for a Site set up before the Console tracked it,
    /// and for the Console itself.
    pub setup_status: Option<SetupStatus>,
    /// What setting the Site up printed, newest line last.
    #[default]
    pub setup_output: String,
    /// What setting the Site up did about each Domain's DNS record, by Domain. A Domain added before
    /// the Console kept these has none.
    #[default]
    pub dns_notes: Json<BTreeMap<String, DnsNote>>,
    /// The Site's own S3 bucket, once its Storage Service has been set up.
    pub storage_bucket: Option<String>,
    /// Where setting up the Storage Service stands. `None` until it is set up.
    pub storage_status: Option<SetupStatus>,
    /// What setting up the Storage Service printed, newest line last.
    #[default]
    pub storage_output: String,
    /// The domains the Site sends email from, its main Domain's first, once its Email Service
    /// has been set up.
    #[default]
    pub email_domains: Json<Vec<String>>,
    /// Where setting up the Email Service stands. `None` until it is set up.
    pub email_status: Option<SetupStatus>,
    /// What setting up the Email Service printed, newest line last.
    #[default]
    pub email_output: String,
    /// The Email Service's AWS key, for the Console alone: a Site's is in its `.env`, but the
    /// Console's `.env` holds the key it manages AWS with.
    #[serde(skip)]
    pub email_key_id: Option<String>,
    #[serde(skip)]
    pub email_secret: Option<Encrypted<String>>,
    /// The domain the Site's public files are served from through CloudFront, such as
    /// cdn.example.com, once its CDN Service has been set up.
    pub cdn_domain: Option<String>,
    /// The domain's free HTTPS certificate in AWS Certificate Manager.
    pub cdn_certificate_arn: Option<String>,
    pub cdn_distribution_id: Option<String>,
    /// The distribution's own name, such as d111111abcdef8.cloudfront.net.
    pub cdn_distribution_domain: Option<String>,
    /// Where setting up the CDN Service stands. `None` until it is set up.
    pub cdn_status: Option<SetupStatus>,
    /// What setting up the CDN Service printed, newest line last.
    #[default]
    pub cdn_output: String,
    /// What the last look for security holes in its packages found. `None` until the first one.
    #[serde(skip)]
    pub package_check: Option<Json<PackageCheck>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl DnsOutcome {
    /// Whether the record is in the Console's own Route 53.
    pub fn is_in_route53(self) -> bool {
        matches!(self, Self::Added | Self::AlreadyThere)
    }
}

impl SiteKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "Laravel Rust",
            Self::Php => "Laravel PHP",
        }
    }
}

impl Site {
    /// The Site name the Console has for itself.
    pub const CONSOLE: &str = "console";

    /// The most Domains a Site answers on, the main one included. cwh3-site-domains checks the same.
    pub const MAX_DOMAINS: usize = 10;

    /// Every Domain the Site answers on, served or redirected, the main one first.
    pub fn all_domains(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.domain.as_str())
            .chain(self.aliases.0.iter().map(String::as_str))
            .chain(self.redirect_domains.0.iter().map(String::as_str))
    }

    /// The Domains that serve the Site: its main Domain and its aliases, not those that redirect.
    pub fn served_domains(&self) -> Vec<String> {
        std::iter::once(self.domain.clone())
            .chain(self.aliases.0.iter().cloned())
            .collect()
    }

    /// Whether this is a copy of a Site that still runs on another server.
    pub fn is_trial_copy(&self) -> bool {
        self.moving_from.is_some()
    }

    pub fn is_offline(&self) -> bool {
        self.offline_at.is_some()
    }

    pub fn is_in_maintenance(&self) -> bool {
        self.maintenance_at.is_some()
    }

    /// Whether the Site is waiting for, or in the middle of, being set up.
    pub fn is_being_set_up(&self) -> bool {
        matches!(self.setup_status, Some(SetupStatus::Queued | SetupStatus::Running))
    }

    /// Whether the Site's setup still has to deal with this Domain's DNS record. Looking the
    /// Domain up before then makes whoever looks remember that it doesn't exist.
    pub fn waits_for_dns_record(&self, domain: &str) -> bool {
        self.is_being_set_up() && !self.dns_notes.0.contains_key(domain)
    }

    /// Whether the Storage Service is waiting for, or in the middle of, being set up.
    pub fn is_setting_up_storage(&self) -> bool {
        matches!(self.storage_status, Some(SetupStatus::Queued | SetupStatus::Running))
    }

    /// Whether the Email Service is waiting for, or in the middle of, being set up.
    pub fn is_setting_up_email(&self) -> bool {
        matches!(self.email_status, Some(SetupStatus::Queued | SetupStatus::Running))
    }

    /// Whether the CDN Service is waiting for, or in the middle of, being set up.
    pub fn is_setting_up_cdn(&self) -> bool {
        matches!(self.cdn_status, Some(SetupStatus::Queued | SetupStatus::Running))
    }

    /// Whether the Site was made before the Console kept a record of setting Sites up, so its
    /// setup has never been recorded. Running it once records it; it won't deploy again.
    pub fn setup_was_never_recorded(&self) -> bool {
        !self.is_console() && self.setup_status.is_none()
    }

    /// Whether the Site's AWS Services (Storage, Email) may be set up: once the Site itself is
    /// set up. Of these the Console uses only Email, for its alerts.
    pub fn can_use_aws_services(&self) -> bool {
        !self.is_console() && !self.is_trial_copy() && self.setup_status == Some(SetupStatus::Succeeded)
    }

    /// Whether the Storage Service may be set up. See [`Self::can_use_aws_services`].
    pub fn can_use_storage(&self) -> bool {
        self.can_use_aws_services()
    }

    /// Whether the Email Service may be set up: as Storage, and the Site needs a Domain to send
    /// from. The Console is set up by bootstrap.sh, so it is always ready.
    pub fn can_use_email(&self) -> bool {
        (self.is_console() || self.can_use_aws_services()) && !self.domain.is_empty()
    }

    /// Whether the CDN Service may be set up: once Storage is, since the CDN serves files from
    /// the Site's bucket.
    pub fn can_use_cdn(&self) -> bool {
        self.can_use_storage()
            && self.storage_status == Some(SetupStatus::Succeeded)
            && self.storage_bucket.as_deref().is_some_and(|bucket| !bucket.is_empty())
    }

    /// Whether a setup, Deployment or Revert is waiting or running, so the Site's Domains can't
    /// change yet.
    pub async fn is_busy(&self) -> laravel::Result<bool> {
        if self.is_being_set_up() {
            return Ok(true);
        }
        crate::models::Deployment::query()
            .filter(crate::models::Deployment::site_id.eq(self.id))
            .filter(crate::models::Deployment::status.is_in([
                crate::models::DeploymentStatus::Queued,
                crate::models::DeploymentStatus::Running,
            ]))
            .exists()
            .await
    }

    pub fn is_php(&self) -> bool {
        self.kind == SiteKind::Php
    }

    /// Whether this is the Console itself, which bootstrap.sh installs and its own scripts deploy.
    pub fn is_console(&self) -> bool {
        self.name == Self::CONSOLE
    }

    /// Whether the live Release was built from `commit` (a full or 12-character SHA). The Console
    /// can be updated outside the Console (bootstrap.sh, `cwh3-update`), so its newest Build may
    /// already be live without a Deployment for it.
    pub fn is_live_commit(&self, commit: &str) -> bool {
        self.live_commit.as_deref().is_some_and(|live| {
            !live.is_empty() && !commit.is_empty() && (live.starts_with(commit) || commit.starts_with(live))
        })
    }

    /// Records the Console's live Release: the one `current` points to. After a Deploy or Revert of
    /// the Console, cwh3-console-restart switches back if the new Release doesn't come up, which
    /// only shows once the Console is running again. The link, not the Release this process runs
    /// from, is the truth: between switching `current` and restarting, the old Release still
    /// answers requests and would otherwise record itself as live again.
    pub async fn sync_console_release(&mut self) -> laravel::Result<()> {
        let release = live_console_release();
        if !self.is_console() || release.is_none() || self.live_release == release {
            return Ok(());
        }
        let commit = release.as_deref().and_then(console_release_commit);
        let site = self;
        update!(site {
            live_release: release,
            live_commit: commit,
        })
        .await
    }
}

/// The Console Release this process runs, from its working directory: bootstrap.sh starts it in
/// `/home/console/current`, a link to `releases/<Release>`. `None` outside the Shared Server.
pub fn running_console_release() -> Option<String> {
    let directory = std::env::current_dir().ok()?;
    let release = directory.file_name()?.to_str()?;
    is_console_release(release).then(|| release.to_owned())
}

/// The Console Release `current` points to, read from the Release this process runs in
/// (`/home/console/releases/<Release>`, whose `../../current` is the link). `None` outside the
/// Shared Server.
pub fn live_console_release() -> Option<String> {
    let directory = std::env::current_dir().ok()?;
    is_console_release(directory.file_name()?.to_str()?).then_some(())?;
    linked_console_release(directory.parent()?.parent()?)
}

/// The Console Release the `current` link in `home` points to.
fn linked_console_release(home: &std::path::Path) -> Option<String> {
    let target = std::fs::read_link(home.join("current")).ok()?;
    let release = target.file_name()?.to_str()?;
    is_console_release(release).then(|| release.to_owned())
}

/// `build-<12 hex>`, or `local-<timestamp>` for a Build bootstrap.sh installed from a file.
pub fn is_console_release(release: &str) -> bool {
    let hex = |text: &str, length: usize| text.len() == length && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let digits = |text: &str, length: usize| text.len() == length && text.bytes().all(|byte| byte.is_ascii_digit());
    release.strip_prefix("build-").is_some_and(|commit| hex(commit, 12))
        || release.strip_prefix("local-").is_some_and(|stamp| digits(stamp, 14))
}

/// The commit a Console Release was built from, when its name says.
pub fn console_release_commit(release: &str) -> Option<String> {
    release.strip_prefix("build-").map(str::to_owned)
}

#[factory(Site)]
pub struct SiteFactory;

impl SiteFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Site> {
        let name = format!("site{}", fake.unique().number(1..100_000u32));
        create!(Site {
            domain: format!("{name}.example.com"),
            repository: format!("example/{name}"),
            port: fake.unique().number(8101..9000i32),
            name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_console_release_is_the_one_current_points_to() {
        let home = std::env::temp_dir().join(format!("cwh3-console-home-{}", std::process::id()));
        std::fs::create_dir_all(home.join("releases/build-bbbbbbbbbbbb")).unwrap();
        let _ = std::fs::remove_file(home.join("current"));

        assert_eq!(linked_console_release(&home), None);

        std::os::unix::fs::symlink("releases/build-bbbbbbbbbbbb", home.join("current")).unwrap();
        assert_eq!(linked_console_release(&home).as_deref(), Some("build-bbbbbbbbbbbb"));

        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn knows_console_release_names() {
        assert!(is_console_release("build-0123456789ab"));
        assert!(is_console_release("local-20261212221100"));
        assert!(!is_console_release("build-xyz"));
        assert!(!is_console_release("cwh3cloud-rs"));
        assert_eq!(
            console_release_commit("build-0123456789ab").as_deref(),
            Some("0123456789ab")
        );
    }
}
