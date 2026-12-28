//! What the Remove Site page needs: what the Shared Server has for a Site, as `cwh3-site-remove`
//! reports it, and what removing the Site leaves outside the server.

use laravel::prelude::*;
use laravel::process::Process;
use serde::Serialize;

use crate::models::{Leftover, Site};
use crate::support::aws::{Aws, REGION, Refusal};
use crate::support::console_name;
use crate::support::route53::{self, Deleted, Kept, Prospect};
use crate::support::site_aws::{self, RemoveAccess, SiteAws};
use crate::support::site_cdn::{CdnRemoval, SiteCdn};

/// The root script the Console runs through sudo to take a Site offline or remove it
/// (docs/adr/0006).
pub const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-remove";

/// What `cwh3-site-remove NAME status` prints.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct ServerState {
    pub offline: bool,
    pub removing: bool,
    /// The final backup's name, once one is taken.
    pub backup: Option<String>,
    pub backups_in_s3: bool,
    pub kept_folder: Option<String>,
    pub database_bytes: Option<u64>,
    pub storage_bytes: Option<u64>,
    /// Whether each was on, or is still on for a Site that is online.
    pub queue: bool,
    pub scheduler: bool,
    pub realtime: bool,
}

/// What the Shared Server has for the Site, or `None` when it couldn't say.
pub async fn server_state(site_name: &str) -> laravel::Result<Option<ServerState>> {
    let result = Process::new(["sudo", "-n", SCRIPT, site_name, "status"])
        .timeout(1.minutes())
        .run()
        .await?;

    Ok(result.successful().then(|| parse(&result.output())))
}

fn parse(output: &str) -> ServerState {
    let mut state = ServerState::default();
    for (key, value) in output.lines().filter_map(|line| line.trim().split_once('=')) {
        let text = || (!value.is_empty()).then(|| value.to_owned());
        match key {
            "offline" => state.offline = value == "yes",
            "removing" => state.removing = value == "yes",
            "backup" => state.backup = text().filter(|name| name != "none"),
            "backups_in" => state.backups_in_s3 = value == "s3",
            "kept" => state.kept_folder = text(),
            "database_bytes" => state.database_bytes = value.parse().ok(),
            "storage_bytes" => state.storage_bytes = value.parse().ok(),
            "queue" => state.queue = value == "on",
            "scheduler" => state.scheduler = value == "on",
            "realtime" => state.realtime = value == "on",
            _ => {}
        }
    }

    state
}

/// What the Site has outside the Shared Server. Removing it leaves these alone, unless one is
/// among [`SiteRemoval::AWS_ITEMS`] and chosen.
pub fn leftovers(site: &Site) -> Vec<Leftover> {
    let console = format!("https://{REGION}.console.aws.amazon.com");
    let repository = Leftover {
        key: "repository".to_owned(),
        label: "GitHub repository".to_owned(),
        names: vec![site.repository.clone()],
        url: Some(format!("https://github.com/{}", site.repository)),
    };
    // Its DNS and what it has in AWS are the real Site's, so they are neither offered nor removed.
    if site.is_trial_copy() {
        return vec![repository];
    }
    let mut leftovers = vec![Leftover {
        key: "dns".to_owned(),
        label: "DNS records".to_owned(),
        names: site.all_domains().map(str::to_owned).collect(),
        url: site
            .dns_notes
            .0
            .values()
            .any(|note| note.outcome.is_in_route53())
            .then(hosted_zones_url),
    }];
    if let Some(distribution) = &site.cdn_distribution_id {
        leftovers.push(Leftover {
            key: "cdn".to_owned(),
            label: "CDN".to_owned(),
            names: site
                .cdn_domain
                .iter()
                .chain(std::iter::once(distribution))
                .cloned()
                .collect(),
            url: Some(format!("{console}/cloudfront/v4/home#/distributions/{distribution}")),
        });
    }
    if let Some(bucket) = &site.storage_bucket {
        leftovers.push(Leftover {
            key: "bucket".to_owned(),
            label: "S3 bucket and its files".to_owned(),
            names: vec![bucket.clone()],
            url: Some(format!("{console}/s3/buckets/{bucket}")),
        });
    }
    if site.storage_status.is_some() || site.email_status.is_some() {
        let user = site_aws::user_name(site);
        leftovers.push(Leftover {
            key: "user".to_owned(),
            label: "AWS user and its key".to_owned(),
            url: Some(format!("{console}/iam/home#/users/details/{user}")),
            names: vec![user],
        });
    }
    if !site.email_domains.0.is_empty() {
        leftovers.push(Leftover {
            key: "email".to_owned(),
            label: "Email domains in Amazon SES".to_owned(),
            names: site.email_domains.0.clone(),
            url: Some(format!("{console}/ses/home#/identities")),
        });
    }
    leftovers.push(repository);

    leftovers
}

fn hosted_zones_url() -> String {
    format!("https://{REGION}.console.aws.amazon.com/route53/v2/hostedzones")
}

fn left_alone(notes: &[String]) -> Option<String> {
    (!notes.is_empty()).then(|| format!("Left alone:\n{}", notes.join("\n")))
}

/// Whether the Console may remove things in AWS, or `None` without an AWS key or a domain of its
/// own to know them by.
pub async fn aws_access() -> Option<RemoveAccess> {
    Some(
        SiteAws::new(Aws::from_config()?)
            .remove_access(&console_name::current()?)
            .await,
    )
}

/// Whether removing something in AWS would work, as far as AWS can say beforehand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Removable,
    /// It is there, and the Console leaves it alone.
    Stays,
    /// It isn't there, so there is nothing to remove.
    Gone,
    /// AWS couldn't be asked.
    Unknown,
}

/// One thing the Remove Site page looked up in AWS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AwsCheck {
    /// The one of [`SiteRemoval::AWS_ITEMS`] it goes with, or `cdn_record` for the CDN domain's
    /// DNS record.
    ///
    /// [`SiteRemoval::AWS_ITEMS`]: crate::models::SiteRemoval::AWS_ITEMS
    pub key: &'static str,
    pub name: String,
    pub state: CheckState,
    /// Why it can't be removed, or couldn't be checked.
    pub reason: Option<String>,
    /// Where to look at a DNS record that stays, if it is in Route 53.
    pub url: Option<String>,
}

/// Looks up what can be removed in AWS along with the Site, and changes nothing. DNS records can
/// be checked with the key the Console always had; the rest only once it `may_remove`.
pub async fn checks(site: &Site, may_remove: bool) -> Vec<AwsCheck> {
    let (Some(aws), Some(console)) = (Aws::from_config(), console_name::current()) else {
        return Vec::new();
    };
    let domains: Vec<&str> = site.all_domains().filter(|domain| !domain.is_empty()).collect();
    let cdn = site.cdn_domain.as_deref().zip(site.cdn_distribution_domain.as_deref());
    let distribution = site.cdn_distribution_id.as_deref().filter(|_| may_remove);
    let has_user = may_remove && (site.storage_status.is_some() || site.email_status.is_some());

    let (records, distribution, user) = tokio::join!(
        route53::prospects(&aws, &domains, cdn),
        async {
            let id = distribution?;
            let checked = SiteCdn::new(aws.clone()).check_owner(id, &console).await;
            Some(owned_check("cdn", id.to_owned(), checked.map(|()| true)))
        },
        async {
            if !has_user {
                return None;
            }
            let checked = SiteAws::new(aws.clone()).check_owner(site, &console).await;
            Some(owned_check("user", site_aws::user_name(site), checked))
        },
    );
    let (domain_records, cdn_record) = records;
    let mut checks: Vec<AwsCheck> = domains
        .iter()
        .zip(domain_records)
        .map(|(domain, prospect)| record_check("dns", domain, prospect))
        .collect();
    if let Some(((domain, _), prospect)) = cdn.zip(cdn_record) {
        checks.push(record_check("cdn_record", domain, prospect));
    }
    checks.extend(distribution);
    checks.extend(user);

    checks
}

fn record_check(key: &'static str, domain: &str, prospect: Prospect) -> AwsCheck {
    let url = matches!(prospect, Prospect::Keeps(Kept::Elsewhere(_))).then(hosted_zones_url);
    let (state, reason) = match prospect {
        Prospect::Deletes => (CheckState::Removable, None),
        Prospect::NoRecord => (CheckState::Gone, Some("Route 53 has no record for it.".to_owned())),
        Prospect::Keeps(Kept::NotInRoute53) => (
            CheckState::Stays,
            Some("Not in this AWS account's Route 53, so remove it where you manage its DNS.".to_owned()),
        ),
        Prospect::Keeps(Kept::Elsewhere(target)) => (
            CheckState::Stays,
            Some(format!("Points at {target}, so the Console leaves it alone.")),
        ),
        Prospect::Unknown(reason) => (CheckState::Unknown, Some(reason)),
    };
    AwsCheck {
        key,
        name: domain.to_owned(),
        state,
        reason,
        url,
    }
}

/// What a look at the owner's label says: whether the thing is there, or why it can't be removed.
fn owned_check(key: &'static str, name: String, checked: Result<bool, Refusal>) -> AwsCheck {
    let (state, reason) = match checked {
        Ok(true) => (CheckState::Removable, None),
        Ok(false) => (CheckState::Gone, Some("It isn't in AWS any more.".to_owned())),
        Err(refusal) if refusal.code.as_deref() == Some("NotThisConsoles") => (
            CheckState::Stays,
            Some("It isn't labeled as made by this Console, so the Console leaves it alone.".to_owned()),
        ),
        Err(refusal) => (CheckState::Unknown, Some(refusal.message)),
    };
    AwsCheck {
        key,
        name,
        state,
        reason,
        url: None,
    }
}

/// How removing something in AWS went.
pub enum AwsRemoval {
    Done {
        /// Whether anything was removed, rather than all of it left alone.
        removed: bool,
        /// What was left alone, and why, for the report.
        note: Option<String>,
        /// The DNS records that are still there.
        left: Option<Leftover>,
    },
    /// AWS needs a few minutes. Holds what for.
    Waits(String),
    Failed(String),
}

/// Removes one of [`SiteRemoval::AWS_ITEMS`]. Safe to repeat.
///
/// [`SiteRemoval::AWS_ITEMS`]: crate::models::SiteRemoval::AWS_ITEMS
pub async fn remove_from_aws(site: &Site, key: &str) -> AwsRemoval {
    let (Some(aws), Some(console)) = (Aws::from_config(), console_name::current()) else {
        return AwsRemoval::Failed("The Console has no AWS key.".to_owned());
    };
    match key {
        "dns" => remove_dns_records(&aws, site).await,
        "cdn" => match SiteCdn::new(aws).remove(site, &console).await {
            Ok(CdnRemoval::Done { kept, record }) => AwsRemoval::Done {
                removed: true,
                note: left_alone(&kept),
                left: record.map(|reason| Leftover {
                    key: "cdn_record".to_owned(),
                    label: "The CDN's DNS record".to_owned(),
                    names: site.cdn_domain.iter().cloned().collect(),
                    url: (reason != Kept::NotInRoute53).then(hosted_zones_url),
                }),
            },
            Ok(CdnRemoval::Waits(reason)) => AwsRemoval::Waits(reason),
            Err(refusal) => AwsRemoval::Failed(refusal.message),
        },
        "user" => match SiteAws::new(aws).remove_user(site, &console).await {
            Ok(()) => AwsRemoval::Done {
                removed: true,
                note: None,
                left: None,
            },
            Err(refusal) => AwsRemoval::Failed(refusal.message),
        },
        _ => AwsRemoval::Failed(format!("The Console can't remove \"{key}\".")),
    }
}

/// Deletes the A record of each of the Site's Domains that points at this server.
async fn remove_dns_records(aws: &Aws, site: &Site) -> AwsRemoval {
    let mut notes = Vec::new();
    let mut names = Vec::new();
    let mut removed = false;
    let mut is_in_route53 = false;
    for domain in site.all_domains().filter(|domain| !domain.is_empty()) {
        match route53::stop_pointing_at_server(aws, domain).await {
            Ok(Deleted::Now) => removed = true,
            Ok(Deleted::NoRecord) => notes.push(format!("{domain}, which has no record in Route 53.")),
            Ok(Deleted::Kept(reason)) => {
                notes.push(format!("{domain}, which {reason}."));
                names.push(domain.to_owned());
                is_in_route53 |= reason != Kept::NotInRoute53;
            }
            Err(reason) => return AwsRemoval::Failed(format!("{domain}: {reason}")),
        }
    }
    AwsRemoval::Done {
        removed,
        note: left_alone(&notes),
        left: (!names.is_empty()).then(|| Leftover {
            key: "dns".to_owned(),
            label: "DNS records".to_owned(),
            names,
            url: is_in_route53.then(hosted_zones_url),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_server_says() {
        let state = parse(
            "offline=yes\nqueue=on\nscheduler=off\nrealtime=on\nremoving=no\nbackup=20261226T190000Z\nbackups_in=s3\nkept=\ndatabase_bytes=7500000\nstorage_bytes=\n",
        );

        assert_eq!(
            state,
            ServerState {
                offline: true,
                removing: false,
                backup: Some("20261226T190000Z".to_owned()),
                backups_in_s3: true,
                kept_folder: None,
                database_bytes: Some(7_500_000),
                storage_bytes: None,
                queue: true,
                scheduler: false,
                realtime: true,
            }
        );
    }

    #[test]
    fn a_skipped_backup_is_no_backup() {
        assert_eq!(parse("offline=yes\nbackup=none\n").backup, None);
    }
}
