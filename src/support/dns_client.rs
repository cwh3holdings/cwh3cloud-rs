//! Asks a zone's own DNS servers for a name's addresses.
//!
//! The server's resolver remembers a "not found" for as long as the zone says (15 minutes in a new
//! Route 53 zone), and an old address for as long as its record says. The zone's own servers always
//! give the record as it is now, and they are the ones Let's Encrypt asks.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use laravel::stream::{self, StreamExt};
use tokio::net::UdpSocket;

const RESOLV_CONF: &str = "/etc/resolv.conf";

/// How long one DNS server gets to answer.
const TIMEOUT: Duration = Duration::from_millis(800);

/// How many of the zone's DNS servers are asked. Route 53 gives each zone four.
const SERVERS: usize = 4;

const A: u16 = 1;
const NS: u16 = 2;
const CNAME: u16 = 5;
const AAAA: u16 = 28;

const NO_ERROR: u8 = 0;
const NAME_ERROR: u8 = 3;

/// One record in a DNS answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    Address(IpAddr),
    /// The name another name stands for.
    Alias(String),
    NameServer(String),
}

/// What one DNS server answered.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    /// Whether the server answers for the zone itself, rather than pointing to others.
    authoritative: bool,
    code: u8,
    records: Vec<Record>,
}

/// The addresses the zone's own DNS servers give for `domain` now, empty when they have none.
/// `None` when they couldn't be asked. While a new record is still spreading over the zone's
/// servers, it counts only once every one that answers has it.
pub async fn addresses(domain: &str) -> Option<Vec<IpAddr>> {
    if domain.parse::<IpAddr>().is_ok() {
        return None;
    }
    let servers = zone_servers(domain).await?;
    let answers: Vec<Vec<IpAddr>> = stream::iter(servers)
        .map(|server| addresses_from(server, domain))
        .buffer_unordered(SERVERS)
        .filter_map(async |answer| answer)
        .collect()
        .await;

    agreed(answers)
}

/// Every address the servers gave, or none at all while one of them has none. `None` without a
/// single answer.
fn agreed(answers: Vec<Vec<IpAddr>>) -> Option<Vec<IpAddr>> {
    if answers.is_empty() {
        return None;
    }
    if answers.iter().any(Vec::is_empty) {
        return Some(Vec::new());
    }
    let mut addresses = Vec::new();
    for address in answers.into_iter().flatten() {
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }

    Some(addresses)
}

/// The A and AAAA addresses one server gives for `domain`, following an alias (CNAME) through the
/// server's own resolver.
async fn addresses_from(server: SocketAddr, domain: &str) -> Option<Vec<IpAddr>> {
    let (four, six) = tokio::join!(ask(server, domain, A, false), ask(server, domain, AAAA, false));
    let (four, six) = (four?, six?);
    let usable = |answer: &Answer| answer.authoritative && matches!(answer.code, NO_ERROR | NAME_ERROR);
    if !usable(&four) || !usable(&six) {
        return None;
    }

    let mut addresses = Vec::new();
    let mut alias = None;
    for record in four.records.into_iter().chain(six.records) {
        match record {
            Record::Address(address) if !addresses.contains(&address) => addresses.push(address),
            Record::Alias(name) => alias = Some(name),
            _ => {}
        }
    }
    if addresses.is_empty()
        && let Some(alias) = alias
    {
        return Some(resolve(&alias).await);
    }

    Some(addresses)
}

/// The DNS servers of the zone that holds `domain`. The search starts one level up, so the
/// resolver never gets to remember that a brand new name doesn't exist.
async fn zone_servers(domain: &str) -> Option<Vec<SocketAddr>> {
    let resolver = resolver().await?;
    for zone in zones(domain) {
        let Some(answer) = ask(resolver, zone, NS, true).await else {
            continue;
        };
        let names: Vec<String> = answer
            .records
            .into_iter()
            .filter_map(|record| match record {
                Record::NameServer(name) => Some(name),
                _ => None,
            })
            .take(SERVERS)
            .collect();
        if names.is_empty() {
            continue;
        }
        let servers: Vec<SocketAddr> = stream::iter(names)
            .map(|name| async move {
                // The Shared Server may have no IPv6 way out.
                let found = resolve(&name).await;
                found
                    .into_iter()
                    .find(IpAddr::is_ipv4)
                    .map(|ip| SocketAddr::new(ip, 53))
            })
            .buffer_unordered(SERVERS)
            .filter_map(async |server| server)
            .collect()
            .await;

        return (!servers.is_empty()).then_some(servers);
    }

    None
}

/// The names that may be the zone of `domain`, nearest first, down to two labels.
fn zones(domain: &str) -> Vec<&str> {
    let mut zones = Vec::new();
    let mut rest = domain;
    if domain.matches('.').count() == 1 {
        zones.push(domain);
    }
    while let Some((_, parent)) = rest.split_once('.') {
        if !parent.contains('.') {
            break;
        }
        zones.push(parent);
        rest = parent;
    }

    zones
}

async fn resolve(name: &str) -> Vec<IpAddr> {
    match tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((name, 53))).await {
        Ok(Ok(found)) => found.map(|address| address.ip().to_canonical()).collect(),
        _ => Vec::new(),
    }
}

/// The DNS server this server asks, from /etc/resolv.conf.
async fn resolver() -> Option<SocketAddr> {
    parse_resolver(&tokio::fs::read_to_string(RESOLV_CONF).await.ok()?)
}

fn parse_resolver(text: &str) -> Option<SocketAddr> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("nameserver"))
            .then(|| words.next())??
            .parse()
            .ok()
            .map(|ip| SocketAddr::new(ip, 53))
    })
}

/// Sends one question and returns the answer, or `None` when none comes in time.
async fn ask(server: SocketAddr, name: &str, kind: u16, recursive: bool) -> Option<Answer> {
    // The id only has to be hard to guess for someone who can't see the question.
    let mut id = [0; 2];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut id).ok()?;
    let question = question(id, name, kind, recursive)?;
    let local: SocketAddr = if server.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };

    let exchange = async {
        let socket = UdpSocket::bind(local).await.ok()?;
        socket.connect(server).await.ok()?;
        socket.send(&question).await.ok()?;
        let mut buffer = [0; 1500];
        loop {
            let length = socket.recv(&mut buffer).await.ok()?;
            let packet = &buffer[..length];
            if packet.starts_with(&id) {
                return parse(packet, kind);
            }
        }
    };

    tokio::time::timeout(TIMEOUT, exchange).await.ok()?
}

/// A DNS question for one name. `None` when the name can't be written as one.
fn question(id: [u8; 2], name: &str, kind: u16, recursive: bool) -> Option<Vec<u8>> {
    let mut packet = id.to_vec();
    // Flags (only "recursion desired"), then one question and nothing else.
    packet.extend([u8::from(recursive), 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        let length = u8::try_from(label.len())
            .ok()
            .filter(|length| (1..=63).contains(length))?;
        packet.push(length);
        packet.extend(label.bytes());
    }
    packet.push(0);
    packet.extend(kind.to_be_bytes());
    packet.extend(1_u16.to_be_bytes());

    Some(packet)
}

/// Reads an answer's records of type `kind`, and any aliases. `None` for a packet that isn't a
/// whole answer.
fn parse(packet: &[u8], kind: u16) -> Option<Answer> {
    let number = |at: usize| Some(u16::from_be_bytes(packet.get(at..at + 2)?.try_into().ok()?));
    let (flags, code) = (*packet.get(2)?, *packet.get(3)? & 0x0f);
    let is_answer = flags & 0x80 != 0;
    let is_cut_short = flags & 0x02 != 0;
    if !is_answer || is_cut_short {
        return None;
    }

    let (questions, count) = (number(4)?, number(6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = name(packet, at)?.1 + 4;
    }
    let mut records = Vec::new();
    for _ in 0..count {
        at = name(packet, at)?.1;
        let (found, length) = (number(at)?, usize::from(number(at + 8)?));
        let data = at + 10;
        let bytes = packet.get(data..data + length)?;
        match found {
            A if kind == A => records.push(Record::Address(IpAddr::from(<[u8; 4]>::try_from(bytes).ok()?))),
            AAAA if kind == AAAA => {
                let address = Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?);
                records.push(Record::Address(IpAddr::V6(address).to_canonical()));
            }
            CNAME => records.push(Record::Alias(name(packet, data)?.0)),
            NS if kind == NS => records.push(Record::NameServer(name(packet, data)?.0)),
            _ => {}
        }
        at = data + length;
    }

    Some(Answer {
        authoritative: flags & 0x04 != 0,
        code,
        records,
    })
}

/// The name at `at` and where the bytes after it start. A name can end in a pointer to an earlier
/// one.
fn name(packet: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut end = None;
    // Each pointer must lead somewhere, and a real name never follows this many.
    for _ in 0..128 {
        let length = usize::from(*packet.get(at)?);
        if length & 0xc0 == 0xc0 {
            end.get_or_insert(at + 2);
            at = (length & 0x3f) << 8 | usize::from(*packet.get(at + 1)?);
        } else if length == 0 {
            return Some((labels.join("."), end.unwrap_or(at + 1)));
        } else {
            labels.push(String::from_utf8_lossy(packet.get(at + 1..at + 1 + length)?).into_owned());
            at += 1 + length;
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An authoritative answer for demo.example.com: the given records after the question, each as
    /// (type, data).
    fn answer(kind: u16, code: u8, records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut packet = question([7, 7], "demo.example.com", kind, false).unwrap();
        packet[2] = 0x84;
        packet[3] = code;
        packet[7] = u8::try_from(records.len()).unwrap();
        for (kind, data) in records {
            // The name as a pointer to the question's.
            packet.extend([0xc0, 12]);
            packet.extend(kind.to_be_bytes());
            packet.extend([0, 1, 0, 0, 1, 44]);
            packet.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
            packet.extend(*data);
        }
        packet
    }

    #[test]
    fn reads_addresses_and_aliases() {
        // "www" and then a pointer to example.com inside the question.
        let alias = [3, b'w', b'w', b'w', 0xc0, 17];
        let read = parse(&answer(A, NO_ERROR, &[(CNAME, &alias), (A, &[192, 0, 2, 10])]), A).unwrap();

        assert!(read.authoritative);
        assert_eq!(
            read.records,
            [
                Record::Alias("www.example.com".to_owned()),
                Record::Address("192.0.2.10".parse().unwrap()),
            ]
        );
    }

    #[test]
    fn a_name_that_doesnt_exist_has_no_records() {
        let read = parse(&answer(A, NAME_ERROR, &[]), A).unwrap();

        assert_eq!((read.code, read.records), (NAME_ERROR, vec![]));
    }

    #[test]
    fn broken_packets_are_refused() {
        let whole = answer(A, NO_ERROR, &[(A, &[192, 0, 2, 10])]);
        for length in 0..whole.len() {
            assert_eq!(parse(&whole[..length], A), None);
        }
        // A name that points at itself.
        assert_eq!(name(&[0xc0, 0], 0), None);
        // A question isn't an answer.
        assert_eq!(parse(&question([7, 7], "example.com", A, true).unwrap(), A), None);
    }

    #[test]
    fn a_record_counts_once_every_server_has_it() {
        let here: IpAddr = "192.0.2.10".parse().unwrap();

        assert_eq!(agreed(vec![vec![here], vec![here]]), Some(vec![here]));
        assert_eq!(agreed(vec![vec![here], vec![]]), Some(vec![]));
        assert_eq!(agreed(vec![]), None);
    }

    #[test]
    fn the_zone_is_looked_for_above_the_domain() {
        assert_eq!(zones("a.demo.example.com"), ["demo.example.com", "example.com"]);
        assert_eq!(zones("demo.example.com"), ["example.com"]);
        assert_eq!(zones("example.com"), ["example.com"]);
        assert_eq!(zones("localhost"), Vec::<&str>::new());
    }

    #[test]
    fn the_resolver_is_read_from_resolv_conf() {
        assert_eq!(
            parse_resolver("# comment\noptions edns0\nnameserver 192.0.2.53\nnameserver 192.0.2.1\n"),
            Some("192.0.2.53:53".parse().unwrap())
        );
        assert_eq!(parse_resolver("search example.com\n"), None);
    }

    #[test]
    fn a_name_too_long_for_dns_isnt_asked() {
        assert_eq!(
            question([0, 0], &format!("{}.example.com", "a".repeat(64)), A, true),
            None
        );
        assert_eq!(question([0, 0], "a..example.com", A, true), None);
    }
}
