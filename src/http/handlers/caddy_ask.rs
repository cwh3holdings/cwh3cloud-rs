//! Caddy's on-demand TLS asks here before it gets a Domain a certificate: the Caddyfile's
//! `on_demand_tls` block, which bootstrap.sh and cwh3-console-deploy write, points at this route.
//! The answer is yes only for a Site's Domain whose DNS already points at this server, so a Site
//! made before its DNS is set waits for it rather than failing Let's Encrypt's checks on someone
//! else's server. Caddy asks again at the next HTTPS visit, so the certificate comes once the
//! DNS is right.
//!
//! Caddy logs a refused question only at debug level, so each answer is noted in
//! `certificate_asks` for the Domain's Certificate page. The Console's own check of this route
//! from that page adds `check=1` and isn't noted, since Caddy didn't ask it.

use laravel::prelude::*;

use crate::http::handlers::domains;
use crate::models::{AskAnswer, CertificateAsk};
use crate::support::domain_dns;

/// The longest name DNS allows. Anything longer isn't noted.
const MAX_DOMAIN_LENGTH: usize = 253;

#[laravel::query]
pub struct Ask {
    domain: Option<String>,
    check: Option<String>,
}

pub async fn ask(Query(query): Query<Ask>, request: Request) -> laravel::Result<Response> {
    // Only Caddy on this server asks, straight to the Console's port. Requests through the
    // Console's own domain come by way of Caddy's reverse proxy, which adds X-Forwarded-For.
    if request.header("x-forwarded-for").is_some() || !request.ip().is_loopback() {
        return Err(laravel::abort(404));
    }

    let domain = normalize(query.domain.as_deref().unwrap_or_default());
    if domain.is_empty() {
        return Err(laravel::abort(403));
    }
    let answer = decide(&domain).await?;
    if query.check.is_none()
        && domain.len() <= MAX_DOMAIN_LENGTH
        && let Err(error) = CertificateAsk::record(&domain, answer).await
    {
        // Noting the answer must never change it.
        tracing::error!(%domain, %error, "couldn't note Caddy's certificate question");
    }
    if answer == AskAnswer::DnsElsewhere {
        tracing::info!(%domain, "certificate waits until the domain's DNS points at this server");
    }

    match answer {
        AskAnswer::Allowed => Ok(StatusCode::OK.into_response()),
        _ => Err(laravel::abort(403)),
    }
}

/// A Domain as Caddy or a person may write it, lowercase and without a trailing dot.
pub fn normalize(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// What the Console answers when Caddy asks about `domain`.
pub async fn decide(domain: &str) -> laravel::Result<AskAnswer> {
    if domains::owner(domain).await?.is_none() {
        return Ok(AskAnswer::UnknownDomain);
    }
    if !domain_dns::points_here(domain).await {
        return Ok(AskAnswer::DnsElsewhere);
    }

    Ok(AskAnswer::Allowed)
}
