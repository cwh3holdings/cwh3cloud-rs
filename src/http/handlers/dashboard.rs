use laravel::inertia::{self, Page, props};
use serde::Serialize;

use crate::models::{SetupStatus, Site};
use crate::support::alerts;
use crate::support::console_update;
use crate::support::domain_progress::{self, DomainProgress};
use crate::support::server_packages;
use crate::support::server_updates;
use crate::support::shared_server;
use crate::support::site_services::{self, Services};

#[derive(Serialize)]
struct SiteSummary {
    name: String,
    repository: String,
    branch: String,
    /// Each Domain that serves the Site, checked over HTTPS.
    domains: Vec<DomainProgress>,
    setup_status: Option<SetupStatus>,
    live_commit: Option<String>,
    deployed_at: Option<laravel::time::Timestamp>,
    auto_deploy: bool,
    offline_at: Option<laravel::time::Timestamp>,
    maintenance_at: Option<laravel::time::Timestamp>,
    /// Whether its app and queue worker are running, or `None` while nothing is deployed.
    services: Option<Services>,
}

#[laravel::auth::page(home)]
pub async fn show() -> laravel::Result<Page> {
    let mut all = Site::query().order_by(Site::name).get().await?;
    for site in &mut all {
        site.sync_console_release().await?;
    }
    let statuses = domain_progress::serving(&all).await?;

    let mut sites = Vec::new();
    for site in all {
        let domains = site
            .served_domains()
            .iter()
            .filter_map(|domain| statuses.get(domain).cloned())
            .collect();
        let services = site_services::of(&site).await;
        sites.push(SiteSummary {
            domains,
            services,
            setup_status: site.setup_status,
            name: site.name,
            repository: site.repository,
            branch: site.branch,
            live_commit: site.live_commit,
            deployed_at: site.deployed_at,
            auto_deploy: site.auto_deploy,
            offline_at: site.offline_at,
            maintenance_at: site.maintenance_at,
        });
    }

    Ok(inertia::render(
        "Dashboard",
        props! {
            sites,
            alerts => alerts::open().await,
            server => shared_server::health().await,
            server_updates => server_updates::summary().await,
            // The optional Server Packages that are installed, by name, or `None` where there is
            // no dpkg to ask.
            server_packages => server_packages::rows().await.map(|rows| {
                rows.into_iter()
                    .filter(|row| row.version.is_some())
                    .map(|row| row.name)
                    .collect::<Vec<_>>()
            }),
            login_command => shared_server::login_command().await,
            github_is_configured => crate::support::github::is_configured(),
            // Lazy, so the once-a-minute refresh of the Sites and Server doesn't evaluate it.
            console_update => inertia::lazy(async || console_update::available().await),
            console_progress => console_update::progress().await?,
        },
    ))
}
