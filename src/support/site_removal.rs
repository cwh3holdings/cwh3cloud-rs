//! What the Remove Site page needs: what the Shared Server has for a Site, as `cwh3-site-remove`
//! reports it, and what removing the Site leaves outside the server.

use laravel::prelude::*;
use laravel::process::Process;
use serde::Serialize;

use crate::models::{Leftover, Site};
use crate::support::aws::{Aws, REGION};
use crate::support::route53::{self, Deleted};
use crate::support::shared_server::console_domain;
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
    let mut leftovers = vec![Leftover {
        key: "dns".to_owned(),
        label: "DNS records".to_owned(),
        names: site.all_domains().map(str::to_owned).collect(),
        url: site
            .dns_notes
            .0
            .values()
            .any(|note| note.outcome.is_in_route53())
            .then(|| format!("{console}/route53/v2/hostedzones")),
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
    leftovers.push(Leftover {
        key: "repository".to_owned(),
        label: "GitHub repository".to_owned(),
        names: vec![site.repository.clone()],
        url: Some(format!("https://github.com/{}", site.repository)),
    });

    leftovers
}

/// Whether the Console may remove things in AWS, or `None` without an AWS key or a domain of its
/// own to know them by.
pub async fn aws_access() -> Option<RemoveAccess> {
    Some(
        SiteAws::new(Aws::from_config()?)
            .remove_access(&console_domain()?)
            .await,
    )
}

/// How removing something in AWS went.
pub enum AwsRemoval {
    Removed {
        /// What was left alone, and why, for the report.
        note: Option<String>,
        /// The Domains whose DNS record is still there.
        domains_left: Vec<String>,
    },
    /// AWS needs a few minutes. Holds what for.
    Waits(String),
    Failed(String),
}

/// Removes one of [`SiteRemoval::AWS_ITEMS`]. Safe to repeat.
///
/// [`SiteRemoval::AWS_ITEMS`]: crate::models::SiteRemoval::AWS_ITEMS
pub async fn remove_from_aws(site: &Site, key: &str) -> AwsRemoval {
    let (Some(aws), Some(console)) = (Aws::from_config(), console_domain()) else {
        return AwsRemoval::Failed("The Console has no AWS key.".to_owned());
    };
    match key {
        "dns" => remove_dns_records(&aws, site).await,
        "cdn" => match SiteCdn::new(aws).remove(site, &console).await {
            Ok(CdnRemoval::Done(kept)) => AwsRemoval::Removed {
                note: (!kept.is_empty()).then(|| format!("Left alone:\n{}", kept.join("\n"))),
                domains_left: Vec::new(),
            },
            Ok(CdnRemoval::Waits(reason)) => AwsRemoval::Waits(reason),
            Err(refusal) => AwsRemoval::Failed(refusal.message),
        },
        "user" => match SiteAws::new(aws).remove_user(site, &console).await {
            Ok(()) => AwsRemoval::Removed {
                note: None,
                domains_left: Vec::new(),
            },
            Err(refusal) => AwsRemoval::Failed(refusal.message),
        },
        _ => AwsRemoval::Failed(format!("The Console can't remove \"{key}\".")),
    }
}

/// Deletes the A record of each of the Site's Domains that points at this server.
async fn remove_dns_records(aws: &Aws, site: &Site) -> AwsRemoval {
    let mut notes = Vec::new();
    let mut domains_left = Vec::new();
    for domain in site.all_domains().filter(|domain| !domain.is_empty()) {
        match route53::stop_pointing_at_server(aws, domain).await {
            Ok(Deleted::Gone) => {}
            Ok(Deleted::Kept(reason)) => {
                notes.push(format!("{domain}, which {reason}."));
                domains_left.push(domain.to_owned());
            }
            Err(reason) => return AwsRemoval::Failed(format!("{domain}: {reason}")),
        }
    }
    AwsRemoval::Removed {
        note: (!notes.is_empty()).then(|| format!("Left alone:\n{}", notes.join("\n"))),
        domains_left,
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
