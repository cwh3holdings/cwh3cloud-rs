//! The Console's name in AWS: what marks the IAM users, buckets and distributions it makes as its
//! own (the `cwh3-console` tag), so two Consoles in one AWS account never touch each other's. A
//! person chooses it, and it stays the same when the Console's domain changes.
//!
//! A Console set up before it had a name goes by its domain until someone names it. Names have no
//! dots, so one never equals another Console's domain.
//!
//! A name is taken by making the IAM user `cwh3-site-console-<name>`, which the Console's own Email
//! Service uses too. AWS makes a user only once, so two Consoles can't both take a name.

use laravel::model::update;

use crate::config::services::SharedServer;
use crate::models::{Leftover, Site, SiteRemoval};
use crate::support::aws::{Aws, Refusal};
use crate::support::console_env_file;
use crate::support::shared_server::console_domain;
use crate::support::site_aws::{self, SiteAws};
use crate::support::site_cdn::SiteCdn;
use crate::support::site_email::SiteEmail;
use crate::support::site_environment;
use crate::support::site_storage::SiteStorage;

/// The setting in the Console's `.env` that holds its name.
pub const KEY: &str = "CONSOLE_NAME";

/// The longest name that still fits in the backups bucket's name. bootstrap.sh checks the same.
pub const MAX_LENGTH: usize = 32;

/// The name a person chose, or `None` for a Console that still goes by its domain.
pub fn chosen() -> Option<String> {
    laravel::config()
        .section::<SharedServer>()
        .console_name
        .clone()
        .filter(|name| !name.is_empty())
}

/// The name saved in the Console's `.env` when this process doesn't have it yet, because the
/// Console is about to restart with it.
pub async fn arriving() -> Option<String> {
    let env = console_env_file::read().await.ok()?;
    let saved = site_environment::parse(&env)
        .ok()?
        .into_iter()
        .rev()
        .find(|(key, _)| key == KEY)
        .map(|(_, name)| name)
        .filter(|name| !name.is_empty())?;

    (chosen().as_deref() != Some(saved.as_str())).then_some(saved)
}

/// What marks this Console's things in AWS: its name, or its domain while it has none.
pub fn current() -> Option<String> {
    chosen().or_else(console_domain)
}

/// How naming the Console went.
pub struct Renamed {
    /// How many things in AWS carry the new name.
    pub labeled: usize,
    /// What is left for a person to know.
    pub note: Option<String>,
}

/// Gives the Console the name `new`: takes it in AWS, moves the label of everything the Console
/// made over to it, and saves it in the Console's `.env`, which restarts the Console. Until that
/// last step the Console goes by its old name, and every step is safe to repeat, so a change that
/// stopped halfway is finished by trying again. The error is a sentence for the person.
pub async fn rename(new: &str) -> laravel::Result<Result<Renamed, String>> {
    let Some(old) = current() else {
        return Ok(Err(
            "The Console doesn't know its own domain. Set APP_URL in its .env first.".to_owned(),
        ));
    };
    if is_changing_aws().await? {
        return Ok(Err(
            "Wait until no Site is being set up or removed, then try again.".to_owned()
        ));
    }

    let mut renamed = Renamed { labeled: 0, note: None };
    if let Some(aws) = Aws::from_config() {
        match move_labels(&aws, &old, new).await? {
            Ok(done) => renamed = done,
            Err(refusal) if refusal.code.as_deref() == Some(site_aws::NAME_TAKEN) => return Ok(Err(refusal.message)),
            Err(refusal) => {
                return Ok(Err(format!(
                    "The name wasn't changed. {} Try again to go on from there.",
                    refusal.message
                )));
            }
        }
    } else {
        renamed.note = Some("It has no AWS key, so it couldn't check whether the name is taken in AWS.".to_owned());
    }

    if let Err(problem) = console_env_file::set(&[(KEY, new)]).await {
        return Ok(Err(problem));
    }
    Ok(Ok(renamed))
}

/// Whether the queue worker is, or soon will be, making or removing things in AWS, which it marks
/// with the name it started with.
async fn is_changing_aws() -> laravel::Result<bool> {
    let is_setting_up = Site::query().get().await?.iter().any(|site| {
        site.is_being_set_up() || site.is_setting_up_storage() || site.is_setting_up_email() || site.is_setting_up_cdn()
    });
    Ok(is_setting_up || SiteRemoval::query().get().await?.iter().any(SiteRemoval::is_busy))
}

async fn move_labels(aws: &Aws, old: &str, new: &str) -> laravel::Result<Result<Renamed, Refusal>> {
    let mut users = SiteAws::new(aws.clone()).named(new);
    if let Err(refusal) = users.take_name(old, new).await {
        return Ok(Err(refusal));
    }

    let mut labeled = 0;
    for site in Site::query().get().await?.iter().filter(|site| !site.is_console()) {
        match relabel_site(aws, site, old, new).await {
            Ok(count) => labeled += count,
            Err(refusal) => return Ok(Err(refusal)),
        }
    }
    // What a removed Site left in AWS, so a new Site of that name can still have it. It may be long
    // gone, and IAM can answer that the Console may not ask, so a refusal doesn't stop anything.
    for removal in SiteRemoval::query().get().await? {
        for (kind, name) in removal.leftovers.0.iter().filter_map(leftover) {
            labeled += usize::from(matches!(relabel(aws, &users, kind, &name, old, new).await, Ok(true)));
        }
    }

    let note = match move_email(aws, &mut users, old).await? {
        Ok(note) => note,
        Err(refusal) => return Ok(Err(refusal)),
    };
    Ok(Ok(Renamed { labeled, note }))
}

/// Moves the label of everything one Site has in AWS from the Console named `old` to the one named
/// `new`, and returns how many things carry the new one. Safe to repeat.
pub async fn relabel_site(aws: &Aws, site: &Site, old: &str, new: &str) -> Result<usize, Refusal> {
    let users = SiteAws::new(aws.clone());
    let mut labeled = 0;
    for (kind, name) in things(site) {
        labeled += usize::from(relabel(aws, &users, kind, &name, old, new).await?);
    }

    Ok(labeled)
}

/// Labels everything a Site that moved here has in AWS as this Console's, and returns how many
/// things carry the label. What another Console has labeled is refused. Safe to repeat.
pub async fn adopt_site(aws: &Aws, site: &Site, name: &str) -> Result<usize, Refusal> {
    let mut labeled = 0;
    for (kind, thing) in things(site) {
        labeled += usize::from(match kind {
            Kind::User => SiteAws::new(aws.clone()).adopt_user(&thing, name).await?,
            Kind::Bucket => SiteStorage::new(aws.clone()).adopt(&thing, name).await?,
            Kind::Distribution => SiteCdn::new(aws.clone()).adopt(&thing, name).await?,
        });
    }

    Ok(labeled)
}

#[derive(Clone, Copy)]
enum Kind {
    User,
    Bucket,
    Distribution,
}

/// What a Site has in AWS that carries the Console's label.
fn things(site: &Site) -> Vec<(Kind, String)> {
    let user =
        (site.storage_status.is_some() || site.email_status.is_some()).then(|| (Kind::User, site_aws::user_name(site)));
    let bucket = site.storage_bucket.clone().map(|bucket| (Kind::Bucket, bucket));
    let distribution = site.cdn_distribution_id.clone().map(|id| (Kind::Distribution, id));
    user.into_iter()
        .chain(bucket)
        .chain(distribution)
        .filter(|(_, name)| !name.is_empty())
        .collect()
}

fn leftover(leftover: &Leftover) -> Option<(Kind, String)> {
    let kind = match leftover.key.as_str() {
        "user" => Kind::User,
        "bucket" => Kind::Bucket,
        // Its names are the CDN's domain, then the distribution.
        "cdn" => Kind::Distribution,
        _ => return None,
    };
    Some((kind, leftover.names.last()?.clone()))
}

async fn relabel(aws: &Aws, users: &SiteAws, kind: Kind, name: &str, old: &str, new: &str) -> Result<bool, Refusal> {
    match kind {
        Kind::User => users.relabel_user(name, old, new).await,
        Kind::Bucket => SiteStorage::new(aws.clone()).relabel(name, old, new).await,
        Kind::Distribution => SiteCdn::new(aws.clone()).relabel(name, old, new).await,
    }
}

/// Moves the Console's own Email Service to the IAM user that carries the new name, with a new
/// key, and deletes the user it had. Returns what a person should know.
async fn move_email(aws: &Aws, users: &mut SiteAws, old: &str) -> laravel::Result<Result<Option<String>, Refusal>> {
    let Some(mut console) = Site::first_where(Site::name.eq(Site::CONSOLE)).await? else {
        return Ok(Ok(None));
    };
    if console.email_status.is_none() {
        return Ok(Ok(None));
    }

    let domains = console.email_domains.0.clone();
    if console.email_key_id.is_some() && !domains.is_empty() {
        let email = SiteEmail::new(aws.clone());
        if let Err(refusal) = email.allow_site_user(users, &console, &domains, &mut Vec::new()).await {
            return Ok(Err(refusal));
        }
        let key = match users.new_key(&console).await {
            Ok(key) => key,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let row = &mut console;
        update!(row {
            email_key_id: key.id,
            email_secret: key.secret,
        })
        .await?;
    }

    // The Console no longer uses the old user, so failing to delete it stops nothing.
    let previous = SiteAws::new(aws.clone()).named(old);
    Ok(Ok(previous.remove_user(&console, old).await.err().map(|refusal| {
        tracing::warn!(%refusal, "couldn't delete the Console's earlier IAM user");
        format!(
            "Its earlier IAM user, {}, is no longer used but couldn't be deleted; you can delete it in AWS.",
            site_aws::console_user_name(old)
        )
    })))
}
