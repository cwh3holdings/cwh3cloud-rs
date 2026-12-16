use laravel::model::update;
use laravel::process;
use laravel::queue::{Queueable, job};

use crate::http::handlers::domains;
use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentTrigger, SetupStatus, Site};
use crate::support::route53::{self, Outcome, Problem};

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
        update!(site {
            setup_status: Some(SetupStatus::Queued),
            setup_output: String::new(),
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
            match route53::point_at_server(domain).await? {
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

        let result = process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-create", &site.name, &site.domain]).await?;
        let output = format!("{}{}", result.output(), result.error_output());
        let port = result.successful().then(|| parse_port(&output)).flatten();
        let Some(port) = port else {
            tracing::error!(site = %site.name, "cwh3-site-create failed");
            log(&mut site, output.trim()).await?;
            return finish(
                &mut site,
                SetupStatus::Failed,
                "Setting up the Site on the server failed.",
            )
            .await;
        };
        update!(site { port: port }).await?;
        log(&mut site, &format!("The Shared Server set up the Site on port {port}.")).await?;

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
