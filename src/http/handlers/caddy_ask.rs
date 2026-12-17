//! Caddy's on-demand TLS asks here before it gets a Domain a certificate: the Caddyfile's
//! `on_demand_tls` block, which bootstrap.sh and cwh3-console-deploy write, points at this route.
//! The answer is yes only for a Site's Domain whose DNS already points at this server, so a Site
//! made before its DNS is set waits for it rather than failing Let's Encrypt's checks on someone
//! else's server. Caddy asks again at the next HTTPS visit, so the certificate comes once the
//! DNS is right.

use laravel::prelude::*;

use crate::http::handlers::domains;
use crate::support::domain_dns;

#[laravel::query]
pub struct Ask {
    domain: Option<String>,
}

pub async fn ask(Query(query): Query<Ask>, request: Request) -> laravel::Result<Response> {
    // Only Caddy on this server asks, straight to the Console's port. Requests through the
    // Console's own domain come by way of Caddy's reverse proxy, which adds X-Forwarded-For.
    if request.header("x-forwarded-for").is_some() || !request.ip().is_loopback() {
        return Err(laravel::abort(404));
    }

    let domain = query
        .domain
        .unwrap_or_default()
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if domain.is_empty() || domains::owner(&domain).await?.is_none() {
        return Err(laravel::abort(403));
    }
    if !domain_dns::points_here(&domain).await {
        tracing::info!(%domain, "certificate waits until the domain's DNS points at this server");
        return Err(laravel::abort(403));
    }

    Ok(StatusCode::OK.into_response())
}
