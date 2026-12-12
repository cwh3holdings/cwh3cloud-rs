use laravel::inertia::{self, Page, props};
use serde::Serialize;

use crate::models::Site;
use crate::support::shared_server;

#[derive(Serialize)]
struct SiteSummary {
    name: String,
    repository: String,
    branch: String,
    domain: String,
    /// Milliseconds `/up` took on the Site's local port, or `None` when it didn't answer 200.
    response_ms: Option<u64>,
    live_commit: Option<String>,
    deployed_at: Option<laravel::time::Timestamp>,
    auto_deploy: bool,
}

#[laravel::auth::page(home)]
pub async fn show() -> laravel::Result<Page> {
    let mut sites = Vec::new();
    for mut site in Site::query().order_by(Site::name).get().await? {
        site.sync_console_release().await?;
        sites.push(SiteSummary {
            response_ms: shared_server::site_response_ms(site.port).await,
            name: site.name,
            repository: site.repository,
            branch: site.branch,
            domain: site.domain,
            live_commit: site.live_commit,
            deployed_at: site.deployed_at,
            auto_deploy: site.auto_deploy,
        });
    }

    Ok(inertia::render(
        "Dashboard",
        props! { sites, server => shared_server::health().await },
    ))
}
