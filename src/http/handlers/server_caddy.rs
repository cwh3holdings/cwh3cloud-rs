use laravel::inertia::{self, Page, props};
use serde::Serialize;
use tokio::task::JoinSet;

use crate::models::Site;
use crate::support::caddy::{self, Certificate};

/// One Domain Caddy answers on.
#[derive(Serialize)]
struct DomainRow {
    domain: String,
    site: String,
    /// The Site's main Domain, when this one only redirects there.
    redirect_to: Option<String>,
    certificate: Option<Certificate>,
}

/// Caddy's state, version and memory, and every Domain it serves with its certificate.
pub async fn show() -> laravel::Result<Page> {
    let service = caddy::service().await;
    let running = service.as_ref().is_some_and(|service| service.state == "active");
    let memory = tokio::fs::read_to_string("/sys/fs/cgroup/system.slice/caddy.service/memory.current")
        .await
        .ok()
        .and_then(|bytes| bytes.trim().parse::<u64>().ok());
    let caddyfile = tokio::fs::read_to_string("/etc/caddy/Caddyfile")
        .await
        .unwrap_or_default();

    let mut rows = Vec::new();
    for site in Site::query().order_by(Site::name).get().await? {
        for domain in std::iter::once(&site.domain).chain(&site.aliases.0) {
            rows.push(row(domain, &site.name, None));
        }
        for domain in &site.redirect_domains.0 {
            rows.push(row(domain, &site.name, Some(site.domain.clone())));
        }
    }

    // Each lookup is a TLS handshake with Caddy, so they run side by side.
    if running {
        let mut lookups = JoinSet::new();
        for (index, row) in rows.iter().enumerate() {
            let domain = row.domain.clone();
            lookups.spawn(async move { (index, caddy::certificate(&domain).await) });
        }
        while let Some(Ok((index, certificate))) = lookups.join_next().await {
            rows[index].certificate = certificate;
        }
    }

    Ok(inertia::render(
        "server/Caddy",
        props! {
            service,
            version => caddy::version().await,
            memory,
            acme_email => caddy::acme_email(&caddyfile),
            domains => rows,
        },
    ))
}

fn row(domain: &str, site: &str, redirect_to: Option<String>) -> DomainRow {
    DomainRow {
        domain: domain.to_owned(),
        site: site.to_owned(),
        redirect_to,
        certificate: None,
    }
}
