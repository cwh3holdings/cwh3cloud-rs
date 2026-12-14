//! Whether a Site's Domains answer over HTTPS, the way a visitor reaches them: a request to
//! Laravel's health route `/up` on each Domain, all at once. Unlike the check on a Site's local
//! port, this also catches DNS that points elsewhere and a missing or broken certificate.

use std::time::{Duration, Instant};

use laravel::http::client::{self, reqwest};
use laravel::stream::{self, StreamExt};
use serde::Serialize;

const TIMEOUT: Duration = Duration::from_secs(5);

/// How many Domains are asked at the same time.
const AT_ONCE: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DomainStatus {
    pub domain: String,
    /// Whether `/up` answered with a 2xx status. A redirect doesn't count.
    pub up: bool,
    /// The HTTP status, or `None` when no answer came (DNS, TLS or connection failure, or timeout).
    pub status: Option<u16>,
    /// How long the answer took, when one came.
    pub milliseconds: Option<u64>,
}

/// Checks each Domain once, in the order given, leaving out repeats.
pub async fn check<I, S>(domains: I) -> Vec<DomainStatus>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut unique: Vec<String> = Vec::new();
    for domain in domains {
        let domain = domain.into();
        if !domain.is_empty() && !unique.contains(&domain) {
            unique.push(domain);
        }
    }

    stream::iter(unique).map(check_one).buffered(AT_ONCE).collect().await
}

async fn check_one(domain: String) -> DomainStatus {
    let started = Instant::now();
    let response = client::get(format!("https://{domain}/up"))
        .timeout(TIMEOUT)
        .configure_transport(|transport| {
            transport
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(TIMEOUT)
        })
        .await;

    match response {
        Ok(response) => DomainStatus {
            up: response.successful(),
            status: Some(response.status().as_u16()),
            milliseconds: Some(started.elapsed().as_millis().try_into().unwrap_or(u64::MAX)),
            domain,
        },
        Err(_) => DomainStatus {
            domain,
            up: false,
            status: None,
            milliseconds: None,
        },
    }
}
