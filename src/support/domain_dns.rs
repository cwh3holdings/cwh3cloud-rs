//! Whether a Domain's DNS already points at this Shared Server. Caddy asks the Console before it
//! gets a Domain a certificate (see `handlers::caddy_ask`), and the Console says yes only once
//! the Domain points here. Until then Let's Encrypt would check the challenge on whatever server
//! the Domain points at, fail, and count the failure against the Domain.

use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use crate::support::shared_server;

/// Caddy waits on the answer during a visitor's TLS handshake, so the lookup can't take long.
const TIMEOUT: Duration = Duration::from_secs(2);

/// The kernel's list of this server's IPv6 addresses.
const IF_INET6: &str = "/proc/net/if_inet6";

/// Whether every address `domain` resolves to belongs to this server. A Domain with an A record
/// here and an AAAA record elsewhere doesn't count, because Let's Encrypt may check either.
pub async fn points_here(domain: &str) -> bool {
    resolves_to(domain, &server_addresses().await).await
}

/// This server's addresses: its public IPv4 address and any global IPv6 addresses.
pub async fn server_addresses() -> Vec<IpAddr> {
    let mut server = server_ipv6().await;
    if let Some(ip) = shared_server::public_ipv4()
        .await
        .and_then(|ip| ip.parse::<IpAddr>().ok())
    {
        server.push(ip);
    }
    server
}

/// Whether every address `domain` resolves to is in `server`. It needs no application, so it can
/// run in a spawned task.
pub async fn resolves_to(domain: &str, server: &[IpAddr]) -> bool {
    lookup(domain)
        .await
        .is_some_and(|addresses| all_ours(&addresses, server))
}

/// The addresses `domain` resolves to on this server, or `None` when the lookup fails or takes
/// too long.
pub async fn lookup(domain: &str) -> Option<Vec<IpAddr>> {
    let found = tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((domain, 443)))
        .await
        .ok()?
        .ok()?;
    let mut addresses: Vec<IpAddr> = Vec::new();
    for address in found.map(|address| address.ip().to_canonical()) {
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }

    Some(addresses)
}

/// Whether `addresses` isn't empty and each one is in `server`.
pub fn all_ours(addresses: &[IpAddr], server: &[IpAddr]) -> bool {
    !addresses.is_empty() && addresses.iter().all(|address| server.contains(address))
}

/// This server's global IPv6 addresses, which a Domain's AAAA records may point at. A server
/// without IPv6 has none.
async fn server_ipv6() -> Vec<IpAddr> {
    tokio::fs::read_to_string(IF_INET6)
        .await
        .map(|text| parse_if_inet6(&text).into_iter().map(IpAddr::V6).collect())
        .unwrap_or_default()
}

/// The global addresses in `/proc/net/if_inet6`. Each line holds the address as 32 hex digits,
/// then the interface index, prefix length, scope (`00` is global), flags and interface name.
pub fn parse_if_inet6(text: &str) -> Vec<Ipv6Addr> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (hex, scope) = (fields.first()?, fields.get(3)?);
            if *scope != "00" || hex.len() != 32 {
                return None;
            }
            u128::from_str_radix(hex, 16).ok().map(Ipv6Addr::from)
        })
        .filter(|address| !address.is_loopback())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ips(list: &[&str]) -> Vec<IpAddr> {
        list.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    #[test]
    fn a_domain_points_here_only_when_every_address_is_this_servers() {
        let server = ips(&["192.0.2.10", "2001:db8::10"]);

        assert!(all_ours(&ips(&["192.0.2.10"]), &server));
        assert!(all_ours(&ips(&["192.0.2.10", "2001:db8::10"]), &server));
        assert!(!all_ours(&ips(&["198.51.100.7"]), &server));
        assert!(!all_ours(&ips(&["192.0.2.10", "2001:db8::99"]), &server));
        assert!(!all_ours(&[], &server));
    }

    #[test]
    fn only_global_ipv6_addresses_are_the_servers() {
        let text = "\
20010db8000000000000000000000010 02 40 00 80 ens5
fe80000000000000040000fffe000001 02 40 20 80 ens5
00000000000000000000000000000001 01 80 10 80 lo
";

        assert_eq!(parse_if_inet6(text), vec!["2001:db8::10".parse::<Ipv6Addr>().unwrap()]);
        assert!(parse_if_inet6("").is_empty());
        assert!(parse_if_inet6("not a line").is_empty());
    }
}
