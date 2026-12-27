//! The Console's host check: Laravel's `TrustHosts`, which turns away a request whose host isn't
//! `APP_URL`'s host or one of its subdomains, with one exception for Caddy's certificate check.
//!
//! Caddy asks `handlers::caddy_ask` before it gets a Site's Domain a certificate, straight at the
//! Console's port, so the request's host is `127.0.0.1`. `TrustHosts` answered it with
//! `400 Bad Request`, and Caddy got no certificate for any Domain. Only that one route, asked
//! that way, skips the check.
//!
//! The Console also answers on the other Domains its Domains page lists as serving it, so a new
//! one works before it becomes the main Domain, and the old one goes on working after.

use laravel::http::middleware::TrustHosts;
use laravel::http::{Middleware, Next, Request, Response};

use crate::models::Site;

/// The route Caddy's on-demand TLS check asks (see `routes::api`).
const CADDY_ASK_PATH: &str = "/api/caddy/ask";

#[derive(Default)]
pub struct TrustConsoleHosts {
    hosts: TrustHosts,
}

impl Middleware for TrustConsoleHosts {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if is_caddy_ask(&request) {
            return Ok(next.run(request).await);
        }

        if let Some(host) = request.header("host").map(name_of)
            && serves_console(&host).await
        {
            return TrustHosts::only([host]).handle(request, next).await;
        }

        self.hosts.handle(request, next).await
    }
}

/// Whether the request is Caddy's certificate check: that route, named by `127.0.0.1`, made
/// straight from this server with nothing forwarded.
fn is_caddy_ask(request: &Request) -> bool {
    request.path() == CADDY_ASK_PATH
        && request.header("host").is_some_and(is_loopback_host)
        && request.header("x-forwarded-for").is_none()
        && request.header("x-forwarded-host").is_none()
        && request.ip().is_loopback()
}

/// Whether `host` is one of the Domains that serve the Console, other than the one in `APP_URL`,
/// which needs no lookup.
async fn serves_console(host: &str) -> bool {
    let app_url = laravel::config().app.url.to_ascii_lowercase();
    let app_host = app_url.split_once("://").map_or(app_url.as_str(), |(_, rest)| rest);
    if name_of(app_host.split('/').next().unwrap_or_default()) == host {
        return false;
    }
    match Site::first_where(Site::name.eq(Site::CONSOLE)).await {
        Ok(site) => site.is_some_and(|site| site.domain == host || site.aliases.0.iter().any(|alias| alias == host)),
        Err(error) => {
            tracing::error!(%error, "couldn't look up the Console's Domains");
            false
        }
    }
}

/// Whether a `Host` header names 127.0.0.1, with or without a port.
fn is_loopback_host(host: &str) -> bool {
    name_of(host) == "127.0.0.1"
}

/// A `Host` header without its port, in lowercase.
fn name_of(host: &str) -> String {
    host.split_once(':').map_or(host, |(name, _)| name).to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_127_0_0_1_is_a_loopback_host() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.0.1:8001"));
        assert!(!is_loopback_host("203.0.113.7:8001"));
        assert!(!is_loopback_host("localhost:8001"));
        assert!(!is_loopback_host("console.example.com"));
        assert!(!is_loopback_host("127.0.0.1.example.com"));
    }
}
