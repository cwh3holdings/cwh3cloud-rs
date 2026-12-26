//! What the Remove Site page needs: what the Shared Server has for a Site, as `cwh3-site-remove`
//! reports it, and what removing the Site leaves outside the server.

use laravel::prelude::*;
use laravel::process::Process;
use serde::Serialize;

use crate::models::{Leftover, Site};
use crate::support::aws::REGION;
use crate::support::site_aws;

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

/// What the Site has outside the Shared Server, which removing it leaves alone.
pub fn leftovers(site: &Site) -> Vec<Leftover> {
    let console = format!("https://{REGION}.console.aws.amazon.com");
    let mut leftovers = vec![Leftover {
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
            label: "S3 bucket and its files".to_owned(),
            names: vec![bucket.clone()],
            url: Some(format!("{console}/s3/buckets/{bucket}")),
        });
    }
    if site.storage_status.is_some() || site.email_status.is_some() {
        let user = site_aws::user_name(site);
        leftovers.push(Leftover {
            label: "AWS user and its key".to_owned(),
            url: Some(format!("{console}/iam/home#/users/details/{user}")),
            names: vec![user],
        });
    }
    if !site.email_domains.0.is_empty() {
        leftovers.push(Leftover {
            label: "Email domains in Amazon SES".to_owned(),
            names: site.email_domains.0.clone(),
            url: Some(format!("{console}/ses/home#/identities")),
        });
    }
    leftovers.push(Leftover {
        label: "GitHub repository".to_owned(),
        names: vec![site.repository.clone()],
        url: Some(format!("https://github.com/{}", site.repository)),
    });

    leftovers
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
