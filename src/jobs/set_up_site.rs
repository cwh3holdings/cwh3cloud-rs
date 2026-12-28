use laravel::db::Json;
use laravel::model::update;
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::queue::{Queueable, job};
use laravel::time::Timestamp;

use crate::http::handlers::domains;
use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentTrigger, DnsNote, DnsOutcome, SetupStatus, Site};
use crate::support::route53::{self, Outcome, Problem};
use crate::support::{background, github, site_email, site_environment, site_main_domain};

const ENV_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-env";
const REALTIME_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-realtime";

/// Sets up a new Site: points its Domains at the Shared Server in Route 53, creates it on the
/// server with `cwh3-site-create` and gives it its other Domains, then deploys its branch. It runs
/// again whenever a Domain is added or removed. Every step is safe to repeat, so a
/// failed setup is simply run again from the Site's page. A Site that already has Deployments
/// isn't deployed again.
#[derive(Queueable)]
pub struct SetUpSite {
    pub site: Site,
}

impl SetUpSite {
    /// Marks the Site as waiting to be set up and queues it for the worker.
    pub async fn queue(site: &mut Site) -> laravel::Result<()> {
        // A record that was in the way or couldn't be added is looked at again.
        let mut notes = site.dns_notes.0.clone();
        notes.retain(|domain, note| {
            site.all_domains().any(|known| known == domain)
                && matches!(note.outcome, DnsOutcome::Added | DnsOutcome::AlreadyThere)
        });
        update!(site {
            setup_status: Some(SetupStatus::Queued),
            setup_output: String::new(),
            dns_notes: Json(notes),
        })
        .await?;
        SetUpSite { site: site.clone() }.dispatch().await?;

        Ok(())
    }
}

#[job(timeout = 25.minutes())]
impl SetUpSite {
    async fn handle(self) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.setup_status != Some(SetupStatus::Queued) {
            return Ok(());
        }
        update!(site {
            setup_status: Some(SetupStatus::Running),
            setup_output: String::new(),
        })
        .await?;

        // DNS first, so Domains in Route 53 point here before anyone visits. Caddy asks the
        // Console before it gets a Domain a certificate, and waits while the Domain's DNS points
        // somewhere else (see handlers::caddy_ask), so a Domain whose DNS is kept elsewhere
        // doesn't hold up the Site.
        let domains: Vec<String> = site.all_domains().map(str::to_owned).collect();
        for domain in &domains {
            let result = route53::point_at_server(domain).await?;
            if result == Ok(Outcome::NotConfigured) {
                for domain in &domains {
                    note_dns(&mut site, domain, &result).await?;
                }
            } else {
                note_dns(&mut site, domain, &result).await?;
            }
            match result {
                Ok(Outcome::NotConfigured) => {
                    log(
                        &mut site,
                        &format!(
                            "The Console has no AWS key, so Route 53 was skipped. Point {} at the Shared Server where its DNS is kept; HTTPS certificates wait until they point here.",
                            domains.join(", ")
                        ),
                    )
                    .await?;
                    break;
                }
                Ok(outcome) => {
                    if let Some(note) = outcome.describe(domain) {
                        log(&mut site, &note).await?;
                    }
                }
                Err(Problem::InUse(reason)) => return finish(&mut site, SetupStatus::Failed, &reason).await,
                Err(Problem::Failed(reason)) => {
                    log(&mut site, &format!("{reason} Add {domain}'s A record yourself.")).await?;
                }
            }
        }

        // bootstrap.sh installed the Console, so only its Domains are left to set.
        if !site.is_console() && !create_on_server(&mut site).await? {
            return finish(
                &mut site,
                SetupStatus::Failed,
                "Setting up the Site on the server failed.",
            )
            .await;
        }

        // The Site's other Domains, which also changes them when a person adds or removes one.
        if let Err(reason) = domains::apply(&site, &site.aliases.0, &site.redirect_domains.0).await? {
            log(&mut site, &reason).await?;
            return finish(
                &mut site,
                SetupStatus::Failed,
                "The Shared Server couldn't change the Site's Domains.",
            )
            .await;
        }

        // A bucket's CORS rule lists the Site's Domains, so it follows them.
        if let Some(line) = crate::jobs::set_up_site_storage::follow_domains(&site).await? {
            log(&mut site, &line).await?;
        }

        // A new main Domain is the Site's own address now, so APP_URL follows it.
        if let Some(replaced) = site.replaced_domain.clone() {
            if replaced != site.domain && site.is_console() {
                note_email(&mut site).await?;
                let webhook = move_webhook(&mut site).await?;
                // Last, because saving restarts the Console, and this worker with it, a few
                // seconds later.
                if let Err(reason) = move_app_url(&mut site, &replaced).await?.and(webhook) {
                    return finish(&mut site, SetupStatus::Failed, &reason).await;
                }
            } else if replaced != site.domain {
                if let Err(reason) = move_app_url(&mut site, &replaced).await? {
                    return finish(&mut site, SetupStatus::Failed, &reason).await;
                }
                note_email(&mut site).await?;
                move_realtime(&mut site).await?;
            }
            update!(site { replaced_domain: None }).await?;
        }

        if site.is_console() {
            return finish(&mut site, SetupStatus::Succeeded, "Done.").await;
        }

        let has_deployments = Deployment::query()
            .filter(Deployment::site_id.eq(site.id))
            .exists()
            .await?;
        if has_deployments {
            return finish(
                &mut site,
                SetupStatus::Succeeded,
                "Done. The Site already has Deployments, so it wasn't deployed again.",
            )
            .await;
        }

        // A Site connected from the server already runs a Release someone put there by hand.
        if let Some(release) = site.live_release.clone() {
            return finish(
                &mut site,
                SetupStatus::Succeeded,
                &format!("Done. The Site is already running {release}, so it wasn't deployed again."),
            )
            .await;
        }

        let line = format!("Deploying {} from {}.", site.branch, site.repository);
        finish(&mut site, SetupStatus::Succeeded, &line).await?;
        RunDeployment::queue(&site, DeploymentKind::Deploy, DeploymentTrigger::Manual, None).await?;

        Ok(())
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut site = Site::find_or_fail(self.site.id).await?;
        if site.is_being_set_up() {
            finish(
                &mut site,
                SetupStatus::Failed,
                &format!("Setting up the Site stopped: {error}"),
            )
            .await?;
        }

        Ok(())
    }
}

/// Creates the Site on the Shared Server and keeps the port it got. False when that failed.
pub(super) async fn create_on_server(site: &mut Site) -> laravel::Result<bool> {
    let mut command = vec!["sudo", "-n", "/opt/cwh3/bin/cwh3-site-create", &site.name, &site.domain];
    if site.is_php() {
        command.push("php");
    }
    let result = process::run(command).await?;
    let output = format!("{}{}", result.output(), result.error_output());
    let port = result.successful().then(|| parse_port(&output)).flatten();
    let Some(port) = port else {
        tracing::error!(site = %site.name, "cwh3-site-create failed");
        log(site, output.trim()).await?;
        return Ok(false);
    };
    update!(site { port: port }).await?;
    log(site, &format!("The Shared Server set up the Site on port {port}.")).await?;

    Ok(true)
}

/// Keeps what happened to a Domain's DNS record, so the Console can say later whether it is on its
/// way or a person has to add it.
async fn note_dns(site: &mut Site, domain: &str, result: &Result<Outcome, Problem>) -> laravel::Result<()> {
    let (outcome, reason) = match result {
        Ok(Outcome::Created(_)) => (DnsOutcome::Added, None),
        Ok(Outcome::AlreadyPointed) => (DnsOutcome::AlreadyThere, None),
        Ok(Outcome::NotConfigured) => (DnsOutcome::NoKey, None),
        Ok(Outcome::NoZone) => (DnsOutcome::NoZone, None),
        Err(Problem::InUse(reason)) => (DnsOutcome::InUse, Some(reason.clone())),
        Err(Problem::Failed(reason)) => (DnsOutcome::Failed, Some(reason.clone())),
    };
    let mut notes = site.dns_notes.0.clone();
    notes.insert(
        domain.to_owned(),
        DnsNote {
            outcome,
            reason,
            at: Timestamp::now(),
        },
    );
    update!(site { dns_notes: Json(notes) }).await
}

/// Moves `APP_URL` in the Site's `.env` from the old main Domain to the new one. Saving restarts a
/// running Site so it reads it. An `APP_URL` someone set to anything else is left alone, except the
/// Console's own, which always is its main Domain. `Err` holds why the setup has to be tried again.
async fn move_app_url(site: &mut Site, replaced: &str) -> laravel::Result<Result<(), String>> {
    let read = process::run(["sudo", "-n", ENV_SCRIPT, &site.name, "show"]).await?;
    if read.failed() {
        return Ok(Err(format!(
            "{} is the main Domain now, but the Site's .env couldn't be read, so APP_URL wasn't changed. Press Try again.",
            site.domain
        )));
    }
    let current = read.output().into_owned();
    let old_url = format!("https://{replaced}");
    let new_url = format!("https://{}", site.domain);

    match site_main_domain::app_url(&current) {
        Some(url) if url == new_url => {
            log(site, &format!("APP_URL in the Site's .env is already {new_url}.")).await?;
        }
        Some(url) if url == old_url || site.is_console() => {
            let result = Process::new([
                "sudo",
                "-n",
                ENV_SCRIPT,
                &site.name,
                "save",
                &site_environment::sha256(&current),
            ])
            .input(site_environment::set_value(&current, "APP_URL", &new_url))
            .timeout(2.minutes())
            .run()
            .await?;
            log(site, format!("{}{}", result.output(), result.error_output()).trim()).await?;
            if result.failed() {
                tracing::error!(site = %site.name, "cwh3-site-env save failed while moving APP_URL");
                return Ok(Err(format!(
                    "{} is the main Domain now, but APP_URL in the Site's .env couldn't be changed. Press Try again.",
                    site.domain
                )));
            }
            log(site, &format!("Set APP_URL={new_url} in the Site's .env.")).await?;
        }
        Some(url) => {
            log(
                site,
                &format!("APP_URL in the Site's .env is {url}, not {old_url}, so it was left as it is."),
            )
            .await?;
        }
        None => log(site, "The Site's .env has no APP_URL, so none was set.").await?,
    }

    let others = site_main_domain::other_lines_naming(&current, replaced);
    if others > 0 {
        let line = if others == 1 {
            format!(
                "1 other line in the Site's .env still names {replaced}. It wasn't changed; check it on the Environment page."
            )
        } else {
            format!(
                "{others} other lines in the Site's .env still name {replaced}. They weren't changed; check them on the Environment page."
            )
        };
        log(site, &line).await?;
    }

    Ok(Ok(()))
}

/// The Email Service keeps sending from the domain it was set up with until it is set up again.
async fn note_email(site: &mut Site) -> laravel::Result<()> {
    if site.email_status != Some(SetupStatus::Succeeded) {
        return Ok(());
    }
    let Some(sending) = site.email_domains.0.first().cloned() else {
        return Ok(());
    };
    let wanted = site_email::sending_domain(&site.domain).await;
    if wanted != sending {
        log(
            site,
            &format!(
                "Email still sends from {} by default. Set up Email again on its page to send from {}.",
                site_email::from_address(&sending),
                site_email::from_address(&wanted)
            ),
        )
        .await?;
    }

    Ok(())
}

/// GitHub tells the Console about pushes at its main Domain, so that address follows the new one.
/// The old Domain keeps taking them while it serves the Console. `Err` holds why the setup has to
/// be tried again.
async fn move_webhook(site: &mut Site) -> laravel::Result<Result<(), String>> {
    if !github::is_configured() {
        return Ok(Ok(()));
    }
    let url = format!("https://{}/github/webhook", site.domain);
    if let Err(error) = github::set_webhook_url(&url).await {
        tracing::error!(%error, "couldn't move the GitHub App's webhook to the new main Domain");
        return Ok(Err(format!(
            "{} is the main Domain now, but GitHub didn't take the new webhook address, {url}. Press Try again before you remove the old Domain.",
            site.domain
        )));
    }
    log(site, &format!("GitHub tells the Console about pushes at {url} now.")).await?;

    Ok(Ok(()))
}

/// Realtime clients are told to connect to the main Domain, so it follows the new one. The old
/// Domain keeps taking connections while it serves the Site.
async fn move_realtime(site: &mut Site) -> laravel::Result<()> {
    let is_on = background::realtime(site)
        .await?
        .is_some_and(|realtime| realtime.enabled);
    if !is_on {
        return Ok(());
    }
    let result = Process::new(["sudo", "-n", REALTIME_SCRIPT, &site.name, "on"])
        .timeout(3.minutes())
        .run()
        .await?;
    let line = if result.successful() {
        format!("Realtime clients connect to {} now.", site.domain)
    } else {
        tracing::error!(site = %site.name, "cwh3-site-realtime on failed while moving the main Domain");
        "Realtime still names the old main Domain. Press Set up again on its page.".to_owned()
    };

    log(site, &line).await
}

async fn log(site: &mut Site, line: &str) -> laravel::Result<()> {
    if line.is_empty() {
        return Ok(());
    }
    let output = if site.setup_output.is_empty() {
        line.to_owned()
    } else {
        format!("{}\n{line}", site.setup_output)
    };
    update!(site { setup_output: output }).await?;

    Ok(())
}

async fn finish(site: &mut Site, status: SetupStatus, line: &str) -> laravel::Result<()> {
    log(site, line).await?;
    update!(site {
        setup_status: Some(status)
    })
    .await?;

    Ok(())
}

/// `cwh3-site-create` ends its output with `port=8101`.
fn parse_port(output: &str) -> Option<i32> {
    output
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("port="))
        .and_then(|port| port.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::parse_port;

    #[test]
    fn reads_the_port_the_script_printed() {
        assert_eq!(parse_port("Creating demo\nport=8102\n"), Some(8102));
        assert_eq!(parse_port("nothing useful"), None);
    }
}
