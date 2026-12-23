//! One Domain's HTTPS certificate and everything that says why it has one or not: the certificate
//! Caddy serves, the Domain's DNS, what the Console answers when Caddy asks whether it may get
//! one, the Console's own check of that answer, and what Caddy logged.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::http::handlers::caddy_ask;
use crate::models::{CertificateAsk, Site};
use crate::support::domain_dns::{self, Lookup};
use crate::support::{caddy, domain_progress, shared_server};

/// How many of Caddy's questions and log lines the page shows.
const ASKS: u64 = 20;
const LOG_LINES: usize = 50;

#[derive(serde::Deserialize)]
pub struct DomainParams {
    domain: String,
}

#[derive(Serialize)]
struct Dns {
    /// What the Domain resolves to now, nothing when it has no record, or `None` when DNS didn't
    /// answer.
    addresses: Option<Vec<String>>,
    /// This server's own addresses.
    server: Vec<String>,
    points_here: bool,
}

pub async fn show(site: Site, Params(params): Params<DomainParams>) -> laravel::Result<Page> {
    let domain = caddy_ask::normalize(&params.domain);
    let role = if site.domain == domain {
        "main"
    } else if site.aliases.0.contains(&domain) {
        "serve"
    } else if site.redirect_domains.0.contains(&domain) {
        "redirect"
    } else {
        return Err(laravel::abort(404));
    };

    let caddy_service = shared_server::unit_status("caddy.service").await;
    let caddy_running = caddy_service.as_ref().is_some_and(|service| service.state == "active");
    // This handshake comes first: when Caddy has no certificate for the Domain, it makes Caddy
    // ask the Console, so the answers below include this visit's.
    let certificate = if caddy_running {
        caddy::certificate(&domain).await
    } else {
        None
    };

    let caddyfile = tokio::fs::read_to_string("/etc/caddy/Caddyfile")
        .await
        .unwrap_or_default();
    let ask_url = caddy::ask_url(&caddyfile);
    let ask_check = match &ask_url {
        Some(url) => Some(caddy::check_ask(url, &domain).await),
        None => None,
    };
    let answer = caddy_ask::decide(&domain).await?;

    let server = domain_dns::server_addresses().await;
    let addresses = match domain_dns::lookup(&domain, &server).await {
        Lookup::Found(addresses) => Some(addresses),
        Lookup::NotFound => Some(Vec::new()),
        Lookup::Failed => None,
    };
    let dns = Dns {
        points_here: addresses
            .as_deref()
            .is_some_and(|addresses| domain_dns::all_ours(addresses, &server)),
        addresses: addresses.map(|addresses| addresses.iter().map(ToString::to_string).collect()),
        server: server.iter().map(ToString::to_string).collect(),
    };

    // Just this Domain, so the page doesn't wait on the Site's other ones.
    let statuses = domain_progress::of_domain(&site, &domain).await?;
    let log = caddy::domain_log(&domain, LOG_LINES).await;
    let asks = CertificateAsk::recent(&domain, ASKS).await?;

    Ok(inertia::render(
        "sites/Certificate",
        props! {
            site,
            domain,
            role,
            caddy_state => caddy_service.map(|service| service.state),
            certificate,
            dns,
            answer,
            statuses,
            ask_url,
            ask_check,
            asks,
            log,
        },
    ))
}
