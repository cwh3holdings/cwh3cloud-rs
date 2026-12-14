//! Points Sites' Domains at the Shared Server in Route 53, with the Console's own AWS key.
//!
//! The Console only ever adds A records. A name that already points somewhere else is left
//! alone and refused, and nothing here creates a hosted zone, which would cost money.

use laravel::http::client;
use laravel::prelude::*;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::config::services::Aws;
use crate::support::shared_server;

const ENDPOINT: &str = "https://route53.amazonaws.com";
const VERSION: &str = "2013-04-01";
/// Route 53 is a global service signed for us-east-1.
const REGION: &str = "us-east-1";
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
                "No Route 53 hosted zone holds {domain}, so add its A record where its DNS is kept."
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
    let config = laravel::config();
    let aws = config.section::<Aws>();
    let (Some(key), Some(secret)) = (
        aws.key.clone().filter(|key| !key.is_empty()),
        aws.secret.clone().filter(|secret| !secret.is_empty()),
    ) else {
        return Ok(Ok(Outcome::NotConfigured));
    };
    let Some(ip) = shared_server::public_ipv4().await else {
        return Ok(Err(Problem::Failed(
            "The Console couldn't work out the Shared Server's IP address. Set SHARED_SERVER_IP.".to_owned(),
        )));
    };
    let route53 = Route53 { key, secret };

    let zone = match route53.hosted_zone_for(domain).await {
        Ok(Some(zone)) => zone,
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
    key: String,
    secret: String,
}

impl Route53 {
    /// The public hosted zone with the longest name that holds `domain`, as its id.
    async fn hosted_zone_for(&self, domain: &str) -> Result<Option<String>, String> {
        let name = fqdn(domain);
        let mut best: Option<(String, usize)> = None;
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
                let zone_name = zone_name.to_ascii_lowercase();
                let holds = name == zone_name || name.ends_with(&format!(".{zone_name}"));
                if holds && best.as_ref().is_none_or(|(_, length)| zone_name.len() > *length) {
                    best = Some((id.trim_start_matches("/hostedzone/").to_owned(), zone_name.len()));
                }
            }
            if first(&body, "IsTruncated") != Some("true") {
                break;
            }
            marker = first(&body, "NextMarker").map(str::to_owned);
            if marker.is_none() {
                break;
            }
        }
        Ok(best.map(|(id, _)| id))
    }

    /// The record sets at exactly `domain`.
    async fn records_named(&self, zone: &str, domain: &str) -> Result<Vec<Record>, String> {
        let name = fqdn(domain);
        let body = self
            .send(
                "GET",
                &format!("/{VERSION}/hostedzone/{zone}/rrset"),
                &[("maxitems", "50"), ("name", &name)],
                "",
            )
            .await?;
        Ok(parse_records(&body, &name))
    }

    /// Adds the record and returns the id of the change, for [`Self::wait_until_live`].
    async fn create_a_record(&self, zone: &str, domain: &str, ip: &str) -> Result<String, String> {
        let body = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<ChangeResourceRecordSetsRequest xmlns="https://route53.amazonaws.com/doc/{version}/">"#,
                "<ChangeBatch><Comment>Added by the CWH3 Cloud Console</Comment><Changes><Change>",
                "<Action>CREATE</Action><ResourceRecordSet><Name>{name}</Name><Type>A</Type><TTL>{ttl}</TTL>",
                "<ResourceRecords><ResourceRecord><Value>{ip}</Value></ResourceRecord></ResourceRecords>",
                "</ResourceRecordSet></Change></Changes></ChangeBatch></ChangeResourceRecordSetsRequest>",
            ),
            version = VERSION,
            name = fqdn(domain),
            ttl = TTL,
            ip = ip,
        );
        let response = self
            .send("POST", &format!("/{VERSION}/hostedzone/{zone}/rrset"), &[], &body)
            .await?;
        first(&response, "Id")
            .map(|id| id.trim_start_matches("/change/").to_owned())
            .ok_or_else(|| "Route 53 didn't say which change it made.".to_owned())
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
    async fn send(&self, method: &str, path: &str, query: &[(&str, &str)], body: &str) -> Result<String, String> {
        let amz_date = Timestamp::now().format("%Y%m%dT%H%M%SZ").to_string();
        let mut sorted: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k), encode(v))).collect();
        sorted.sort();
        let query_string = sorted
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        let authorization = authorization(
            &self.key,
            &self.secret,
            &Signed {
                method,
                path,
                query: &query_string,
                amz_date: &amz_date,
                body,
            },
        );
        let url = if query_string.is_empty() {
            format!("{ENDPOINT}{path}")
        } else {
            format!("{ENDPOINT}{path}?{query_string}")
        };
        let request = if method == "POST" {
            client::post(url).body(body.to_owned(), "text/xml")
        } else {
            client::get(url)
        };
        let response = request
            .header("x-amz-date", amz_date)
            .header("authorization", authorization)
            .await
            .map_err(|error| format!("Route 53 couldn't be reached: {error}"))?;
        let text = response.text().into_owned();
        if response.status().is_success() {
            return Ok(text);
        }
        let message = first(&text, "Message")
            .map(unescape)
            .unwrap_or_else(|| response.status().to_string());
        tracing::error!(status = %response.status(), %message, "Route 53 refused a request");
        Err(format!("Route 53 refused the change: {message}"))
    }
}

struct Signed<'a> {
    method: &'a str,
    path: &'a str,
    /// Already encoded and sorted.
    query: &'a str,
    amz_date: &'a str,
    body: &'a str,
}

/// An AWS Signature Version 4 `Authorization` header.
fn authorization(key: &str, secret: &str, request: &Signed<'_>) -> String {
    let date = &request.amz_date[..8];
    let host = ENDPOINT.trim_start_matches("https://");
    let canonical = format!(
        "{}\n{}\n{}\nhost:{host}\nx-amz-date:{}\n\nhost;x-amz-date\n{}",
        request.method,
        request.path,
        request.query,
        request.amz_date,
        hex(&Sha256::digest(request.body.as_bytes())),
    );
    let scope = format!("{date}/{REGION}/route53/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        request.amz_date,
        hex(&Sha256::digest(canonical.as_bytes()))
    );
    let mut signing_key = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    for part in [REGION, "route53", "aws4_request"] {
        signing_key = hmac(&signing_key, part.as_bytes());
    }
    let signature = hex(&hmac(&signing_key, string_to_sign.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={key}/{scope}, SignedHeaders=host;x-amz-date, Signature={signature}")
}

/// HMAC-SHA256 (RFC 2104).
pub(crate) fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().to_vec()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Percent-encodes everything but AWS's unreserved characters.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn fqdn(domain: &str) -> String {
    format!("{}.", domain.trim_end_matches('.').to_ascii_lowercase())
}

fn parse_records(xml: &str, name: &str) -> Vec<Record> {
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
            Some(Record { kind, values })
        })
        .collect()
}

/// The text inside every `<tag>…</tag>`, which must not nest.
fn blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else { break };
        found.push(&after[..end]);
        rest = &after[end + close.len()..];
    }
    found
}

fn first<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    blocks(xml, tag).into_iter().next()
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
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
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn requests_are_signed_as_aws_documents() {
        // AWS's Signature Version 4 example signing key, from its documentation.
        let secret = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
        let mut key = hmac(format!("AWS4{secret}").as_bytes(), b"20120215");
        for part in ["us-east-1", "iam", "aws4_request"] {
            key = hmac(&key, part.as_bytes());
        }
        assert_eq!(
            hex(&key),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );

        let header = authorization(
            "AKIDEXAMPLE",
            secret,
            &Signed {
                method: "GET",
                path: "/2013-04-01/hostedzone",
                query: "",
                amz_date: "20261214T190000Z",
                body: "",
            },
        );
        assert!(header.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261214/us-east-1/route53/aws4_request, \
             SignedHeaders=host;x-amz-date, Signature="
        ));
    }

    #[test]
    fn query_values_are_encoded_for_signing() {
        assert_eq!(encode("app.example.com."), "app.example.com.");
        assert_eq!(encode("a b/c*"), "a%20b%2Fc%2A");
        assert_eq!(fqdn("App.Example.com"), "app.example.com.");
    }
}
