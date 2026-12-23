//! Whether a Site's Domains answer over HTTPS, the way a visitor reaches them: a request to
//! Laravel's health route `/up` on each Domain, all at once. Unlike the check on a Site's local
//! port, this also catches DNS that points elsewhere and a missing or broken certificate.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use laravel::http::client::{self, reqwest};
use laravel::stream::{self, StreamExt};
use serde::Serialize;
use tokio::net::TcpStream;

/// How long a Domain gets to answer.
pub const TIMEOUT: Duration = Duration::from_secs(5);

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
    /// When no answer came, which step failed, so the Console can say it in words.
    pub problem: Option<Problem>,
}

/// The step that failed when a Domain gave no HTTP answer, from the server's point of view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// The server's DNS lookup found no address for the Domain.
    NoDns,
    /// The Domain has an address, but nothing there accepted a connection on port 443.
    NoConnection,
    /// A connection on port 443 opened, but the HTTPS request on it failed: the TLS handshake,
    /// such as a missing certificate or one for another name, or the connection closing early.
    Https,
    /// No answer came within the time limit.
    Timeout,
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

    stream::iter(unique)
        .map(|domain| check_one(domain, Vec::new(), TIMEOUT))
        .buffered(AT_ONCE)
        .collect()
        .await
}

/// Checks one Domain at `addresses`, or at the ones this server's resolver gives when there are
/// none. The resolver can still say "not found" for a while after a record was added.
pub async fn check_one(domain: String, addresses: Vec<IpAddr>, timeout: Duration) -> DomainStatus {
    let addresses: Vec<SocketAddr> = addresses.into_iter().map(|address| (address, 443).into()).collect();
    let name = domain.clone();
    let at = addresses.clone();
    let started = Instant::now();
    let response = client::get(format!("https://{domain}/up"))
        .timeout(timeout)
        .configure_transport(move |transport| {
            let transport = transport
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(timeout);
            if at.is_empty() {
                transport
            } else {
                transport.resolve_to_addrs(&name, &at)
            }
        })
        .await;

    match response {
        Ok(response) => DomainStatus {
            up: response.successful(),
            status: Some(response.status().as_u16()),
            milliseconds: Some(started.elapsed().as_millis().try_into().unwrap_or(u64::MAX)),
            problem: None,
            domain,
        },
        Err(error) => {
            let problem = if error.is_timeout() {
                Problem::Timeout
            } else {
                find_problem(&domain, addresses).await
            };
            DomainStatus {
                domain,
                up: false,
                status: None,
                milliseconds: None,
                problem: Some(problem),
            }
        }
    }
}

/// Retraces a failed request one step at a time: DNS, then a plain connection on port 443. When
/// both work, what failed was the HTTPS request itself.
async fn find_problem(domain: &str, addresses: Vec<SocketAddr>) -> Problem {
    let addresses = if addresses.is_empty() {
        match tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((domain, 443))).await {
            Err(_) => return Problem::Timeout,
            Ok(Err(_)) => return Problem::NoDns,
            Ok(Ok(addresses)) => addresses.collect(),
        }
    } else {
        addresses
    };
    if addresses.is_empty() {
        return Problem::NoDns;
    }
    match tokio::time::timeout(TIMEOUT, TcpStream::connect(&addresses[..])).await {
        Err(_) => Problem::Timeout,
        Ok(Err(_)) => Problem::NoConnection,
        Ok(Ok(_)) => Problem::Https,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_name_that_cant_exist_has_no_dns() {
        // .invalid is reserved and never resolves.
        assert_eq!(find_problem("nothing.invalid", Vec::new()).await, Problem::NoDns);
    }

    #[tokio::test]
    async fn a_closed_port_has_no_connection() {
        // Nothing listens on 443 in a test run, and localhost always resolves.
        assert_eq!(find_problem("localhost", Vec::new()).await, Problem::NoConnection);
    }
}
