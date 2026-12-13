use std::collections::HashMap;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::{self, Process};
use serde::Serialize;
use tokio::task::JoinSet;

use crate::models::Site;
use crate::support::caddy::{self, Certificate, CertificateAttempt};
use crate::support::shared_server;

/// One Domain Caddy answers on.
#[derive(Serialize)]
struct DomainRow {
    domain: String,
    site: String,
    /// The Site's main Domain, when this one only redirects there.
    redirect_to: Option<String>,
    certificate: Option<Certificate>,
    /// The newest try Caddy logged at getting this Domain's certificate.
    last_attempt: Option<CertificateAttempt>,
}

const LOG_SCRIPT: &str = "/opt/cwh3/bin/cwh3-caddy-log";
const RESTART_SCRIPT: &str = "/opt/cwh3/bin/cwh3-caddy-restart";

/// Caddy's state, version and memory, and every Domain it serves with its certificate.
pub async fn show() -> laravel::Result<Page> {
    let service = shared_server::unit_status("caddy.service").await;
    let running = service.as_ref().is_some_and(|service| service.state == "active");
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

    let mut attempts = certificate_attempts().await;
    for row in &mut rows {
        row.last_attempt = attempts.remove(&row.domain);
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
        last_attempt: None,
    }
}

/// What Caddy logged about getting certificates, read through its whitelisted root script
/// (docs/adr/0006), or nothing when the journal can't be read.
async fn certificate_attempts() -> HashMap<String, CertificateAttempt> {
    match Process::new(["sudo", "-n", LOG_SCRIPT])
        .timeout(15.seconds())
        .run()
        .await
    {
        Ok(result) if result.successful() => caddy::certificate_attempts(&result.output()),
        _ => Default::default(),
    }
}

/// Restarts Caddy through its whitelisted root script, so it tries again at once for every
/// certificate it is missing.
pub async fn restart(session: Session) -> laravel::Result<Redirect> {
    let restarted = process::run(["sudo", "-n", RESTART_SCRIPT])
        .await
        .is_ok_and(|result| result.successful());

    let status = if restarted {
        "Caddy restarted and is asking Let's Encrypt again for any certificate it's missing. This page shows the result within a minute or two."
    } else {
        "Caddy couldn't be restarted. Check `journalctl -u caddy` on the server."
    };
    session.flash("status", status.to_owned());

    Ok(redirect!(show))
}
