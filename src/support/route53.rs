//! Points Sites' Domains at the Shared Server in Route 53, with the Console's own AWS key.
//!
//! The Console adds records, deletes ones that point at this server or at a Site's CDN when the
//! Site is removed, and changes the address of a Site's Domains when it moves here from another
//! server ([`move_address`]). Otherwise a name that already points somewhere else is left alone and
//! refused, and nothing here creates a hosted zone, which would cost money.

use std::fmt;

use crate::support::aws::{Aws, Request, blocks, escape, first, unescape};
use crate::support::shared_server;

const HOST: &str = "route53.amazonaws.com";
const VERSION: &str = "2013-04-01";
const TTL: u32 = 300;
/// How long to wait between asking Route 53 whether a change has reached all its DNS servers.
const WAIT_SECONDS: u64 = 5;
/// How many times to ask, so about two minutes in all.
const WAIT_ATTEMPTS: u64 = 24;

/// What happened to a Domain's DNS record.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The Console has no AWS key, so the record is left for a person to add.
    NotConfigured,
    /// None of the account's public hosted zones holds the Domain.
    NoZone,
    /// An A record already points the Domain at the Shared Server.
    AlreadyPointed,
    /// The Console added the A record. Holds why Route 53 couldn't confirm that all its DNS
    /// servers have it, if it couldn't.
    Created(Option<String>),
}

/// Why a Domain couldn't be pointed at the Shared Server.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    /// The Domain already has a record that points somewhere else.
    InUse(String),
    /// Route 53 couldn't be reached or refused the request.
    Failed(String),
}

impl Outcome {
    /// A sentence for the person who added the Domain.
    pub fn describe(&self, domain: &str) -> Option<String> {
        match self {
            Self::NotConfigured => None,
            Self::NoZone => Some(format!(
                "No Route 53 hosted zone holds {domain}, so add its A record where its DNS is kept. \
                 Its HTTPS certificate waits until it points here."
            )),
            Self::AlreadyPointed => Some(format!("Route 53 already points {domain} here.")),
            Self::Created(None) => Some(format!(
                "Route 53 now points {domain} here, and all of its DNS servers have the record."
            )),
            Self::Created(Some(reason)) => Some(format!(
                "Route 53 now points {domain} here. {reason} So the first HTTPS certificate request may fail; \
                 Caddy tries again by itself, waiting longer each time."
            )),
        }
    }
}

/// Adds an A record pointing `domain` at the Shared Server, unless one is already there.
pub async fn point_at_server(domain: &str) -> laravel::Result<Result<Outcome, Problem>> {
    let Some(aws) = Aws::from_config() else {
        return Ok(Ok(Outcome::NotConfigured));
    };
    let Some(ip) = shared_server::public_ipv4().await else {
        return Ok(Err(Problem::Failed(
            "The Console couldn't work out the Shared Server's IP address. Set SHARED_SERVER_IP.".to_owned(),
        )));
    };
    let route53 = Route53 { aws };

    let zone = match route53.hosted_zone_for(domain).await {
        Ok(Some((zone, _))) => zone,
        Ok(None) => return Ok(Ok(Outcome::NoZone)),
        Err(reason) => return Ok(Err(Problem::Failed(reason))),
    };
    let records = match route53.records_named(&zone, domain).await {
        Ok(records) => records,
        Err(reason) => return Ok(Err(Problem::Failed(reason))),
    };
    match decide(&records, domain, &ip) {
        Decision::AlreadyPointed => return Ok(Ok(Outcome::AlreadyPointed)),
        Decision::InUse(reason) => return Ok(Err(Problem::InUse(reason))),
        Decision::Create => {}
    }
    let change = match route53.create_a_record(&zone, domain, &ip).await {
        Ok(change) => change,
        Err(reason) => return Ok(Err(Problem::Failed(reason))),
    };
    // Let's Encrypt looks the Domain up as soon as Caddy has an entry for it, and a lookup that
    // comes before the record has spread fails the certificate. Route 53 says INSYNC once all of
    // its DNS servers for the zone have the change.
    Ok(Ok(Outcome::Created(route53.wait_until_live(&change).await)))
}

/// The address in `domain`'s A record, or `None` when it has no address record. `Err` says why it
/// can't be moved: it isn't in Route 53, or has something other than one plain A record.
pub async fn address_of(aws: &Aws, domain: &str) -> Result<Option<String>, String> {
    let route53 = Route53 { aws: aws.clone() };
    let Some((zone, _)) = route53.hosted_zone_for(domain).await? else {
        return Err(format!(
            "{domain} isn't in this AWS account's Route 53, so the Console can't switch it over."
        ));
    };
    plain_address(&route53.record_sets(&zone, domain).await?, domain)
}

/// Points `domain` at the address `to` instead of `from`, in one step, so it never has no address.
/// Waits until all of Route 53's DNS servers have it. A Domain that points anywhere else by now is
/// left alone. Safe to repeat.
pub async fn move_address(aws: &Aws, domain: &str, from: &str, to: &str) -> Result<(), String> {
    let route53 = Route53 { aws: aws.clone() };
    let Some((zone, _)) = route53.hosted_zone_for(domain).await? else {
        return Err(format!("{domain} isn't in this AWS account's Route 53."));
    };
    match plain_address(&route53.record_sets(&zone, domain).await?, domain)? {
        Some(address) if address == to => return Ok(()),
        Some(address) if address == from => {}
        Some(address) => {
            return Err(format!(
                "{domain} points at {address}, not at {from}, so it was left alone."
            ));
        }
        None => return Err(format!("{domain} has no A record in Route 53.")),
    }
    let change = route53.change_record("UPSERT", &zone, domain, "A", to).await?;
    match route53.wait_until_live(&change).await {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

/// The one address in Route 53's list of record sets for `domain`.
fn plain_address(body: &str, domain: &str) -> Result<Option<String>, String> {
    let sets: Vec<_> = record_sets_named(body, &fqdn(domain))
        .into_iter()
        .filter(|(record, _)| matches!(record.kind.as_str(), "A" | "AAAA" | "CNAME"))
        .collect();
    match sets.as_slice() {
        [] => Ok(None),
        [(record, xml)]
            if record.kind == "A"
                && record.values.len() == 1
                && blocks(xml, "AliasTarget").is_empty()
                && first(xml, "SetIdentifier").is_none() =>
        {
            Ok(Some(record.values[0].clone()))
        }
        _ => Err(format!(
            "{domain} has more than one plain A record in Route 53 (such as an AAAA record, a CNAME or an alias), \
             which the Console can't switch over."
        )),
    }
}

/// The name of the Route 53 hosted zone that holds `domain`, such as `example.com` for
/// `www.example.com`. `None` without the Console's AWS key, outside Route 53, or when Route 53
/// can't be asked.
pub async fn zone_name_for(domain: &str) -> Option<String> {
    let route53 = Route53 {
        aws: Aws::from_config()?,
    };
    route53
        .hosted_zone_for(domain)
        .await
        .ok()
        .flatten()
        .map(|(_, name)| name)
}

/// Adds a CNAME record `name` → `value`, such as one of a domain's DKIM records for SES, unless
/// it is already there. Returns what happened, for a setup log, or why the name can't be used:
/// any other record already at that name is left alone. Like the A records, nothing is ever
/// changed or deleted.
pub async fn add_cname(name: &str, value: &str) -> Result<String, String> {
    let Some(aws) = Aws::from_config() else {
        return Ok(format!(
            "Add a CNAME record for {name} pointing at {value} where its DNS is kept."
        ));
    };
    let route53 = Route53 { aws };
    let Some((zone, zone_name)) = route53.hosted_zone_for(name).await? else {
        return Ok(format!(
            "{name} isn't in a Route 53 hosted zone, so add a CNAME record for it pointing at {value} where its DNS is kept."
        ));
    };
    let records = route53.records_named(&zone, name).await?;
    if let Some(record) = records.first() {
        let points_at_value = record.kind == "CNAME"
            && record.values.len() == 1
            && record.values[0].trim_end_matches('.').eq_ignore_ascii_case(value);
        if points_at_value {
            return Ok(format!("{name} already points at {value}."));
        }
        let target = if record.values.is_empty() {
            "an alias".to_owned()
        } else {
            record.values.join(", ")
        };
        return Err(format!(
            "{name} already has a {} record in Route 53 ({target}). Remove it in Route 53 first.",
            record.kind
        ));
    }
    route53.create_record(&zone, name, "CNAME", value).await?;
    Ok(format!(
        "Added a CNAME record for {name} → {value} in Route 53 ({zone_name})."
    ))
}

/// Route 53's own hosted zone ID for every CloudFront distribution, which alias records name.
/// See <https://docs.aws.amazon.com/Route53/latest/APIReference/API_AliasTarget.html>.
const CLOUDFRONT_ZONE: &str = "Z2FDTNDATAQYW2";

/// Points `name`, such as a Site's CDN domain, at a CloudFront distribution with alias A and AAAA
/// records, unless they are already there. Returns what happened, for a setup log, or why the
/// name can't be used: any other A, AAAA or CNAME record at it is left alone.
pub async fn point_at_cloudfront(name: &str, distribution: &str) -> Result<String, String> {
    let Some(aws) = Aws::from_config() else {
        return Ok(format!(
            "Add a CNAME record for {name} pointing at {distribution} where its DNS is kept."
        ));
    };
    let route53 = Route53 { aws };
    let Some((zone, zone_name)) = route53.hosted_zone_for(name).await? else {
        return Ok(format!(
            "{name} isn't in a Route 53 hosted zone, so add a CNAME record for it pointing at {distribution} where its DNS is kept."
        ));
    };
    let target = fqdn(distribution);
    let mut missing = vec!["A", "AAAA"];
    for record in route53.records_named(&zone, name).await? {
        if !matches!(record.kind.as_str(), "A" | "AAAA" | "CNAME") {
            continue;
        }
        let is_ours = record.kind != "CNAME" && record.values.len() == 1 && fqdn(&record.values[0]) == target;
        if is_ours {
            missing.retain(|kind| *kind != record.kind);
            continue;
        }
        let points_at = if record.values.is_empty() {
            "an alias".to_owned()
        } else {
            record.values.join(", ")
        };
        return Err(format!(
            "{name} already has a {} record in Route 53 ({points_at}). Remove it in Route 53 first.",
            record.kind
        ));
    }
    if missing.is_empty() {
        return Ok(format!("{name} already points at {distribution}."));
    }
    route53.create_aliases(&zone, name, &missing, distribution).await?;
    Ok(format!(
        "Added alias records for {name} → {distribution} in Route 53 ({zone_name})."
    ))
}

/// Why a record is left alone. Reads as the end of a sentence about its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    NotInRoute53,
    /// Holds what it points at instead.
    Elsewhere(String),
}

impl fmt::Display for Kept {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInRoute53 => write!(formatter, "isn't in this AWS account's Route 53"),
            Self::Elsewhere(target) => write!(formatter, "points at {target}"),
        }
    }
}

/// What became of a record that should go.
#[derive(Debug, PartialEq, Eq)]
pub enum Deleted {
    Now,
    /// There was no record at that name.
    NoRecord,
    Kept(Kept),
}

/// What deleting a record would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prospect {
    Deletes,
    NoRecord,
    Keeps(Kept),
    /// Route 53 couldn't be asked. Holds why.
    Unknown(String),
}

/// Deletes the Domain's A record if it points at the Shared Server, and leaves any other alone.
pub async fn stop_pointing_at_server(aws: &Aws, domain: &str) -> Result<Deleted, String> {
    delete_records(aws, domain, &["A"], &server_ip().await?).await
}

/// What [`stop_pointing_at_server`] would do for each Domain and, for a CDN's domain and its
/// distribution, [`stop_pointing_at_cloudfront`]. Changes nothing, and lists the hosted zones only
/// once, because Route 53 answers just a few requests a second.
pub async fn prospects(aws: &Aws, domains: &[&str], cdn: Option<(&str, &str)>) -> (Vec<Prospect>, Option<Prospect>) {
    let route53 = Route53 { aws: aws.clone() };
    let zones = route53.zones().await;
    let ip = server_ip().await;
    let mut server = Vec::new();
    for domain in domains {
        server.push(route53.prospect(&zones, domain, &["A"], &ip).await);
    }
    let cdn = match cdn {
        Some((name, distribution)) => {
            let target = Ok(distribution.to_owned());
            Some(route53.prospect(&zones, name, &["A", "AAAA"], &target).await)
        }
        None => None,
    };

    (server, cdn)
}

async fn server_ip() -> Result<String, String> {
    shared_server::public_ipv4()
        .await
        .ok_or_else(|| "The Console couldn't work out the Shared Server's IP address. Set SHARED_SERVER_IP.".to_owned())
}

/// Deletes the alias records that point `name` at a CloudFront distribution, and no others.
pub async fn stop_pointing_at_cloudfront(aws: &Aws, name: &str, distribution: &str) -> Result<Deleted, String> {
    delete_records(aws, name, &["A", "AAAA"], distribution).await
}

/// Deletes the CNAME record `name` → `value`, and no other.
pub async fn delete_cname(aws: &Aws, name: &str, value: &str) -> Result<Deleted, String> {
    delete_records(aws, name, &["CNAME"], value).await
}

/// Deletes the records at `name` of these types whose only value is `target`.
async fn delete_records(aws: &Aws, name: &str, kinds: &[&str], target: &str) -> Result<Deleted, String> {
    let route53 = Route53 { aws: aws.clone() };
    let Some((zone, _)) = route53.hosted_zone_for(name).await? else {
        return Ok(Deleted::Kept(Kept::NotInRoute53));
    };
    let body = route53.record_sets(&zone, name).await?;
    let (ours, elsewhere) = split_records(&body, name, kinds, target);
    if !ours.is_empty() {
        route53.delete(&zone, &ours).await?;
        return Ok(Deleted::Now);
    }
    Ok(if elsewhere.is_empty() {
        Deleted::NoRecord
    } else {
        Deleted::Kept(Kept::Elsewhere(elsewhere.join(", ")))
    })
}

/// The record sets at `name` of these types whose only value is `target`, as Route 53's own XML,
/// and what its other address records point at.
fn split_records<'a>(body: &'a str, name: &str, kinds: &[&str], target: &str) -> (Vec<&'a str>, Vec<String>) {
    let mut ours = Vec::new();
    let mut elsewhere = Vec::new();
    for (record, xml) in record_sets_named(body, &fqdn(name)) {
        if !matches!(record.kind.as_str(), "A" | "AAAA" | "CNAME") {
            continue;
        }
        // The Console never makes a record with a routing policy, which has an identifier.
        let is_ours = kinds.contains(&record.kind.as_str())
            && record.values.len() == 1
            && fqdn(&record.values[0]) == fqdn(target)
            && first(xml, "SetIdentifier").is_none();
        if is_ours {
            ours.push(xml);
        } else {
            elsewhere.extend(record.values);
        }
    }

    (ours, elsewhere)
}

/// Whether one of the account's public hosted zones holds `domain`. `false` without an AWS key.
pub async fn holds(domain: &str) -> bool {
    zone_name_for(domain).await.is_some()
}

/// A record set at one name, as Route 53 lists it.
#[derive(Debug, PartialEq, Eq)]
struct Record {
    kind: String,
    /// The values, or the alias target's DNS name.
    values: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Create,
    AlreadyPointed,
    InUse(String),
}

/// Leaves a name alone when an A, AAAA or CNAME record already sends it somewhere else.
fn decide(records: &[Record], domain: &str, ip: &str) -> Decision {
    let mut pointed = false;
    for record in records {
        if !matches!(record.kind.as_str(), "A" | "AAAA" | "CNAME") {
            continue;
        }
        if record.kind == "A" && record.values == [ip] {
            pointed = true;
            continue;
        }
        let target = record.values.join(", ");
        return Decision::InUse(format!(
            "{domain} already has a {} record in Route 53 pointing at {target}. Remove it first, or use another Domain.",
            record.kind
        ));
    }
    if pointed {
        Decision::AlreadyPointed
    } else {
        Decision::Create
    }
}

struct Route53 {
    aws: Aws,
}

impl Route53 {
    /// The public hosted zone with the longest name that holds `domain`, as its id and its name
    /// (without the final dot).
    async fn hosted_zone_for(&self, domain: &str) -> Result<Option<(String, String)>, String> {
        Ok(zone_of(&self.zones().await?, domain))
    }

    /// The account's public hosted zones, as their ids and names (with the final dot).
    async fn zones(&self) -> Result<Vec<(String, String)>, String> {
        let mut zones = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let query = marker
                .iter()
                .map(|marker| ("marker", marker.as_str()))
                .collect::<Vec<_>>();
            let body = self.send("GET", &format!("/{VERSION}/hostedzone"), &query, "").await?;
            for zone in blocks(&body, "HostedZone") {
                if first(zone, "PrivateZone") == Some("true") {
                    continue;
                }
                let (Some(id), Some(zone_name)) = (first(zone, "Id"), first(zone, "Name")) else {
                    continue;
                };
                zones.push((
                    id.trim_start_matches("/hostedzone/").to_owned(),
                    zone_name.to_ascii_lowercase(),
                ));
            }
            if first(&body, "IsTruncated") != Some("true") {
                break;
            }
            marker = first(&body, "NextMarker").map(str::to_owned);
            if marker.is_none() {
                break;
            }
        }
        Ok(zones)
    }

    async fn prospect(
        &self,
        zones: &Result<Vec<(String, String)>, String>,
        name: &str,
        kinds: &[&str],
        target: &Result<String, String>,
    ) -> Prospect {
        let (zones, target) = match (zones, target) {
            (Ok(zones), Ok(target)) => (zones, target),
            (Err(reason), _) | (_, Err(reason)) => return Prospect::Unknown(reason.clone()),
        };
        let Some((zone, _)) = zone_of(zones, name) else {
            return Prospect::Keeps(Kept::NotInRoute53);
        };
        let body = match self.record_sets(&zone, name).await {
            Ok(body) => body,
            Err(reason) => return Prospect::Unknown(reason),
        };
        let (ours, elsewhere) = split_records(&body, name, kinds, target);
        if !ours.is_empty() {
            Prospect::Deletes
        } else if elsewhere.is_empty() {
            Prospect::NoRecord
        } else {
            Prospect::Keeps(Kept::Elsewhere(elsewhere.join(", ")))
        }
    }

    /// The record sets at exactly `domain`.
    async fn records_named(&self, zone: &str, domain: &str) -> Result<Vec<Record>, String> {
        let body = self.record_sets(zone, domain).await?;
        Ok(parse_records(&body, &fqdn(domain)))
    }

    /// Route 53's own list of record sets, which starts at `domain`.
    async fn record_sets(&self, zone: &str, domain: &str) -> Result<String, String> {
        self.send(
            "GET",
            &format!("/{VERSION}/hostedzone/{zone}/rrset"),
            &[("maxitems", "50"), ("name", &fqdn(domain))],
            "",
        )
        .await
    }

    /// Deletes record sets, given exactly as Route 53 listed them, which it asks for.
    async fn delete(&self, zone: &str, record_sets: &[&str]) -> Result<(), String> {
        let changes: String = record_sets
            .iter()
            .map(|set| format!("<Change><Action>DELETE</Action><ResourceRecordSet>{set}</ResourceRecordSet></Change>"))
            .collect();
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<ChangeResourceRecordSetsRequest xmlns="https://route53.amazonaws.com/doc/{version}/">"#,
                "<ChangeBatch><Comment>Deleted by the CWH3 Cloud Console</Comment><Changes>{changes}</Changes>",
                "</ChangeBatch></ChangeResourceRecordSetsRequest>",
            ),
            version = VERSION,
            changes = changes,
        );
        self.send("POST", &format!("/{VERSION}/hostedzone/{zone}/rrset"), &[], &body)
            .await
            .map(|_| ())
    }

    /// Adds an A record and returns the id of the change, for [`Self::wait_until_live`].
    async fn create_a_record(&self, zone: &str, domain: &str, ip: &str) -> Result<String, String> {
        self.create_record(zone, domain, "A", ip).await
    }

    /// Adds one record and returns the id of the change.
    async fn create_record(&self, zone: &str, name: &str, kind: &str, value: &str) -> Result<String, String> {
        self.change_record("CREATE", zone, name, kind, value).await
    }

    /// Adds one record (`CREATE`), or replaces the one that is there (`UPSERT`), and returns the id
    /// of the change.
    async fn change_record(
        &self,
        action: &str,
        zone: &str,
        name: &str,
        kind: &str,
        value: &str,
    ) -> Result<String, String> {
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<ChangeResourceRecordSetsRequest xmlns="https://route53.amazonaws.com/doc/{version}/">"#,
                "<ChangeBatch><Comment>Set by the CWH3 Cloud Console</Comment><Changes><Change>",
                "<Action>{action}</Action><ResourceRecordSet><Name>{name}</Name><Type>{kind}</Type><TTL>{ttl}</TTL>",
                "<ResourceRecords><ResourceRecord><Value>{value}</Value></ResourceRecord></ResourceRecords>",
                "</ResourceRecordSet></Change></Changes></ChangeBatch></ChangeResourceRecordSetsRequest>",
            ),
            version = VERSION,
            action = action,
            name = fqdn(name),
            kind = kind,
            ttl = TTL,
            value = escape(value),
        );
        let response = self
            .send("POST", &format!("/{VERSION}/hostedzone/{zone}/rrset"), &[], &body)
            .await?;
        first(&response, "Id")
            .map(|id| id.trim_start_matches("/change/").to_owned())
            .ok_or_else(|| "Route 53 didn't say which change it made.".to_owned())
    }

    /// Adds alias records of the given types pointing `name` at a CloudFront distribution.
    async fn create_aliases(&self, zone: &str, name: &str, kinds: &[&str], distribution: &str) -> Result<(), String> {
        let changes: String = kinds
            .iter()
            .map(|kind| {
                format!(
                    concat!(
                        "<Change><Action>CREATE</Action><ResourceRecordSet><Name>{name}</Name><Type>{kind}</Type>",
                        "<AliasTarget><HostedZoneId>{zone}</HostedZoneId><DNSName>{target}</DNSName>",
                        "<EvaluateTargetHealth>false</EvaluateTargetHealth></AliasTarget>",
                        "</ResourceRecordSet></Change>",
                    ),
                    name = fqdn(name),
                    kind = kind,
                    zone = CLOUDFRONT_ZONE,
                    target = escape(&fqdn(distribution)),
                )
            })
            .collect();
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<ChangeResourceRecordSetsRequest xmlns="https://route53.amazonaws.com/doc/{version}/">"#,
                "<ChangeBatch><Comment>Added by the CWH3 Cloud Console</Comment><Changes>{changes}</Changes>",
                "</ChangeBatch></ChangeResourceRecordSetsRequest>",
            ),
            version = VERSION,
            changes = changes,
        );
        self.send("POST", &format!("/{VERSION}/hostedzone/{zone}/rrset"), &[], &body)
            .await
            .map(|_| ())
    }

    /// Asks Route 53 every few seconds whether the change is INSYNC. Returns why it couldn't be
    /// confirmed, or `None` once it is live.
    async fn wait_until_live(&self, change: &str) -> Option<String> {
        for attempt in 0..WAIT_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_secs(WAIT_SECONDS)).await;
            }
            match self.send("GET", &format!("/{VERSION}/change/{change}"), &[], "").await {
                Ok(body) if first(&body, "Status") == Some("INSYNC") => return None,
                Ok(_) => {}
                Err(reason) => {
                    return Some(format!(
                        "Route 53 couldn't say whether the record has spread ({reason})."
                    ));
                }
            }
        }
        Some(format!(
            "Route 53 couldn't confirm the record had spread within {} seconds.",
            WAIT_SECONDS * WAIT_ATTEMPTS
        ))
    }

    /// Sends a signed request and returns the response body, or Route 53's reason it failed.
    async fn send(
        &self,
        method: &'static str,
        path: &str,
        query: &[(&str, &str)],
        body: &str,
    ) -> Result<String, String> {
        let mut request = Request::new("route53", "Route 53", HOST, method, path).body(body, "text/xml");
        for (name, value) in query {
            request = request.query(name, value);
        }
        self.aws.send(request).await.map_err(|refusal| refusal.message)
    }
}

fn fqdn(domain: &str) -> String {
    format!("{}.", domain.trim_end_matches('.').to_ascii_lowercase())
}

/// The zone with the longest name that holds `domain`, as its id and its name (without the final dot).
fn zone_of(zones: &[(String, String)], domain: &str) -> Option<(String, String)> {
    let name = fqdn(domain);
    zones
        .iter()
        .filter(|(_, zone)| name == *zone || name.ends_with(&format!(".{zone}")))
        .max_by_key(|(_, zone)| zone.len())
        .map(|(id, zone)| (id.clone(), zone.trim_end_matches('.').to_owned()))
}

fn parse_records(xml: &str, name: &str) -> Vec<Record> {
    record_sets_named(xml, name)
        .into_iter()
        .map(|(record, _)| record)
        .collect()
}

/// The record sets at exactly `name`, each with its own XML.
fn record_sets_named<'a>(xml: &'a str, name: &str) -> Vec<(Record, &'a str)> {
    blocks(xml, "ResourceRecordSet")
        .into_iter()
        .filter(|set| {
            first(set, "Name")
                .map(|found| unescape(found).to_ascii_lowercase())
                .as_deref()
                == Some(name)
        })
        .filter_map(|set| {
            let kind = first(set, "Type")?.to_owned();
            let mut values: Vec<String> = blocks(set, "Value").into_iter().map(unescape).collect();
            if let Some(alias) = blocks(set, "AliasTarget").first() {
                values.extend(first(alias, "DNSName").map(unescape));
            }
            Some((Record { kind, values }, set))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: &str, values: &[&str]) -> Record {
        Record {
            kind: kind.to_owned(),
            values: values.iter().map(|value| (*value).to_owned()).collect(),
        }
    }

    #[test]
    fn a_name_pointing_elsewhere_is_refused() {
        let ip = "192.0.2.10";
        assert_eq!(decide(&[], "app.example.com", ip), Decision::Create);
        assert_eq!(
            decide(&[record("TXT", &["\"v=spf1\""])], "app.example.com", ip),
            Decision::Create
        );
        assert_eq!(
            decide(&[record("A", &[ip])], "app.example.com", ip),
            Decision::AlreadyPointed
        );
        assert!(matches!(
            decide(&[record("A", &["198.51.100.1"])], "app.example.com", ip),
            Decision::InUse(reason) if reason.contains("198.51.100.1")
        ));
        assert!(matches!(
            decide(
                &[record("A", &[ip]), record("AAAA", &["2001:db8::1"])],
                "app.example.com",
                ip
            ),
            Decision::InUse(_)
        ));
        assert!(matches!(
            decide(&[record("CNAME", &["elsewhere.example.net"])], "app.example.com", ip),
            Decision::InUse(_)
        ));
    }

    #[test]
    fn records_at_other_names_are_ignored() {
        let xml = "<ListResourceRecordSetsResponse><ResourceRecordSets>\
            <ResourceRecordSet><Name>app.example.com.</Name><Type>A</Type><TTL>300</TTL>\
            <ResourceRecords><ResourceRecord><Value>192.0.2.10</Value></ResourceRecord></ResourceRecords></ResourceRecordSet>\
            <ResourceRecordSet><Name>app.example.com.</Name><Type>AAAA</Type>\
            <AliasTarget><HostedZoneId>Z1</HostedZoneId><DNSName>d1.cloudfront.net.</DNSName></AliasTarget></ResourceRecordSet>\
            <ResourceRecordSet><Name>apps.example.com.</Name><Type>A</Type>\
            <ResourceRecords><ResourceRecord><Value>198.51.100.1</Value></ResourceRecord></ResourceRecords></ResourceRecordSet>\
            </ResourceRecordSets><IsTruncated>false</IsTruncated></ListResourceRecordSetsResponse>";

        assert_eq!(
            parse_records(xml, "app.example.com."),
            vec![record("A", &["192.0.2.10"]), record("AAAA", &["d1.cloudfront.net."])]
        );
    }

    #[test]
    fn domains_are_compared_as_fully_qualified_names() {
        assert_eq!(fqdn("App.Example.com"), "app.example.com.");
    }
}
