use laravel::http::client;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::process;
use laravel::validation::invalid;

use serde::Serialize;

use crate::models::{Deployment, DeploymentKind, DeploymentStatus, Site};
use crate::support::shared_server;

/// Names the Shared Server keeps for itself, as in `server/lib/cwh3-site.sh`.
const RESERVED_NAMES: [&str; 10] = [
    "root", "postgres", "caddy", "www-data", "ubuntu", "admin", "console", "cwh3", "nobody", "sites",
];

#[laravel::input]
#[validate(authenticated)]
pub struct StoreSite {
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A[a-z][a-z0-9_]{1,30}\z")
            .message("Use 2 to 31 lowercase letters, numbers or underscores, starting with a letter."),
        unique(Site::name)
    )]
    name: String,
    #[validate(
        required,
        regex(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z").message("Use owner/name, like example/my-app.")
    )]
    repository: String,
    #[validate(required, regex(r"\A[A-Za-z0-9._/-]{1,100}\z"))]
    branch: String,
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}\z")
            .message("Enter a domain like app.example.com, without https://."),
        unique(Site::domain)
    )]
    domain: String,
}

pub async fn create() -> Page {
    inertia::render("sites/Create", props! {})
}

pub async fn store(session: Session, Valid(form): Valid<StoreSite>) -> laravel::Result<Redirect> {
    if RESERVED_NAMES.contains(&form.name.as_str()) {
        invalid!(name => "That name is used by the Shared Server. Pick another one.");
    }

    if let Some(owner) = super::domains::owner(&form.domain).await? {
        invalid!(domain => format!("{} already belongs to {owner}.", form.domain));
    }

    // Until the GitHub App is connected, Builds can only be downloaded from public repositories.
    let repository = client::get(format!("https://api.github.com/repos/{}", form.repository))
        .header("user-agent", "cwh3-console")
        .await;
    match repository {
        Ok(response) if response.status().is_success() => {}
        Ok(_) => invalid!(repository => "GitHub can't find that repository. For now it must be public."),
        Err(_) => invalid!(repository => "GitHub couldn't be reached. Try again in a minute."),
    }

    let dns = match super::domains::point_dns(&form.domain).await? {
        Ok(note) => note,
        Err(reason) => invalid!(domain => reason),
    };

    let result = process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-create", &form.name, &form.domain]).await?;
    let port = result.successful().then(|| parse_port(&result.output())).flatten();
    let Some(port) = port else {
        let reason = result.error_output().trim().lines().last().unwrap_or("").to_owned();
        tracing::error!(site = %form.name, %reason, "cwh3-site-create failed");
        invalid!(name => format!("The Shared Server couldn't create the Site. {reason}"));
    };

    let site = create!(Site {
        name: form.name,
        repository: form.repository,
        branch: form.branch,
        domain: form.domain,
        port,
    })
    .await?;
    if let Some(note) = dns {
        session.flash("status", note);
    }

    Ok(redirect!(show, &site))
}

/// The Shared Server keeps this many Releases of each Site, so only they can be reverted to.
const RELEASES_KEPT: usize = 5;

#[derive(Serialize)]
struct DeploymentRow {
    #[serde(flatten)]
    deployment: Deployment,
    can_revert: bool,
}

pub async fn show(mut site: Site) -> laravel::Result<Page> {
    site.sync_console_release().await?;
    let deployments = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .order_by(Deployment::id.desc())
        .limit(20)
        .get()
        .await?;

    let mut kept_releases: Vec<&str> = Vec::new();
    for release in deployments
        .iter()
        .filter(|deployment| {
            deployment.kind == DeploymentKind::Deploy && deployment.status == DeploymentStatus::Succeeded
        })
        .filter_map(|deployment| deployment.release.as_deref())
    {
        if kept_releases.len() < RELEASES_KEPT && !kept_releases.contains(&release) {
            kept_releases.push(release);
        }
    }
    let rows: Vec<DeploymentRow> = deployments
        .iter()
        .map(|deployment| {
            let release = deployment.release.as_deref();
            let can_revert = deployment.kind == DeploymentKind::Deploy
                && deployment.status == DeploymentStatus::Succeeded
                && release.is_some_and(|release| kept_releases.contains(&release))
                && release != site.live_release.as_deref();
            DeploymentRow {
                deployment: deployment.clone(),
                can_revert,
            }
        })
        .collect();
    let is_busy = deployments.iter().any(|deployment| !deployment.is_finished());

    Ok(inertia::render(
        "sites/Show",
        props! {
            response_ms => shared_server::site_response_ms(site.port).await,
            is_console => site.is_console(),
            site,
            deployments => rows,
            is_busy,
            server_ip => shared_server::public_ipv4().await,
        },
    ))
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
