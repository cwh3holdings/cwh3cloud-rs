use laravel::inertia::{self, Page, props};
use serde::Serialize;

use crate::models::{SetupStatus, Site};
use crate::support::console_update;
use crate::support::domain_check::{self, DomainStatus};
use crate::support::shared_server;

#[derive(Serialize)]
struct SiteSummary {
    name: String,
    repository: String,
    branch: String,
    /// Each Domain that serves the Site, checked over HTTPS.
    domains: Vec<DomainStatus>,
    setup_status: Option<SetupStatus>,
    live_commit: Option<String>,
    deployed_at: Option<laravel::time::Timestamp>,
    auto_deploy: bool,
}

#[laravel::auth::page(home)]
pub async fn show() -> laravel::Result<Page> {
    let mut all = Site::query().order_by(Site::name).get().await?;
    for site in &mut all {
        site.sync_console_release().await?;
    }
    let statuses = domain_check::check(all.iter().flat_map(Site::served_domains)).await;

    let mut sites = Vec::new();
    for site in all {
        let domains = site
            .served_domains()
            .iter()
            .filter_map(|domain| statuses.iter().find(|status| &status.domain == domain).cloned())
            .collect();
        sites.push(SiteSummary {
            domains,
            setup_status: site.setup_status,
            name: site.name,
            repository: site.repository,
            branch: site.branch,
            live_commit: site.live_commit,
            deployed_at: site.deployed_at,
            auto_deploy: site.auto_deploy,
        });
    }

    Ok(inertia::render(
        "Dashboard",
        props! {
            sites,
            server => shared_server::health().await,
            login_command => shared_server::login_command().await,
            github_is_configured => crate::support::github::is_configured(),
            // Lazy, so the once-a-minute refresh of the Sites and Server doesn't evaluate it.
            console_update => inertia::lazy(async || console_update::available().await),
            console_progress => console_update::progress().await?,
        },
    ))
}
