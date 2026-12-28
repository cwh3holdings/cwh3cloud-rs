//! Caddy, the web server in front of every Site, and the HTTPS certificates it serves.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use tokio_rustls::rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use x509_cert::Certificate as X509;
use x509_cert::der::Decode;
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::GeneralName;

use laravel::http::client::{self, reqwest};

use crate::models::{CertificateAsk, Site};
use crate::support::domain_dns;

const LOG_SCRIPT: &str = "/opt/cwh3/bin/cwh3-caddy-log";

/// How long the Console leaves a Domain alone after Caddy failed to get its certificate. Every
/// HTTPS connection to such a Domain, the Console's own checks included, makes Caddy ask Let's
/// Encrypt again, which allows a name 5 failures an hour and gives one back every 12 minutes
/// (<https://letsencrypt.org/docs/rate-limits/>).
const HOLD_OFF_SECONDS: i64 = 15 * 60;

/// How long Caddy works on one certificate before it gives up (certmagic's limit for on-demand
/// certificates). Connections that come meanwhile wait for the same one.
const OBTAIN_SECONDS: i64 = 180;

/// The longest certificate error shown; Let's Encrypt's details can run long.
const MAX_ERROR_CHARS: usize = 400;

/// How long to wait for Caddy to answer one handshake.
const TLS_TIMEOUT: Duration = Duration::from_secs(3);

/// How long the Console's own check of the ask route may take. Caddy waits on that route during
/// a visitor's handshake, so a slow answer is a problem of its own.
const ASK_TIMEOUT: Duration = Duration::from_secs(5);

/// The certificate Caddy serves for one Domain.
#[derive(Debug, PartialEq, Serialize)]
pub struct Certificate {
    pub issuer: Option<String>,
    pub valid_from: Timestamp,
    pub expires: Timestamp,
    pub covers_domain: bool,
    pub state: CertificateState,
}

impl Certificate {
    /// Whether browsers accept it for the Domain.
    pub fn is_usable(&self) -> bool {
        self.covers_domain && matches!(self.state, CertificateState::Valid | CertificateState::RenewalOverdue)
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CertificateState {
    Valid,
    /// Less than a sixth of its lifetime is left, though Caddy renews at a third.
    RenewalOverdue,
    WrongDomain,
    Expired,
}

/// One Domain Caddy answers on.
#[derive(Debug, Serialize)]
pub struct DomainRow {
    pub domain: String,
    pub site: String,
    /// The Site's main Domain, when this one only redirects there.
    pub redirect_to: Option<String>,
    pub certificate: Option<Certificate>,
    /// The newest try Caddy logged at getting this Domain's certificate.
    pub last_attempt: Option<CertificateAttempt>,
    /// When Caddy started on the certificate it is getting right now.
    pub getting_since: Option<Timestamp>,
    /// Whether the Domain has no certificate because its DNS doesn't point at this server yet.
    /// Caddy only asks Let's Encrypt for one once it does (see `handlers::caddy_ask`).
    pub waiting_for_dns: bool,
    /// What the Console answered the last time Caddy asked whether it may get this Domain a
    /// certificate. `None` when Caddy hasn't asked in the last 30 days, or its question never
    /// reached the Console's ask route.
    pub last_ask: Option<CertificateAsk>,
}

/// Every Domain of every Site, with the certificate Caddy serves for it when Caddy is
/// `running`, and the newest certificate error Caddy logged for it.
pub async fn domains(running: bool) -> laravel::Result<Vec<DomainRow>> {
    let mut rows = Vec::new();
    for site in Site::query().order_by(Site::name).get().await? {
        for domain in std::iter::once(&site.domain).chain(&site.aliases.0) {
            rows.push(row(domain, &site.name, None));
        }
        for domain in &site.redirect_domains.0 {
            rows.push(row(domain, &site.name, Some(site.domain.clone())));
        }
    }

    let now = Timestamp::now();
    let mut tries = tries().await;
    let mut leave_alone = Vec::new();
    for row in &mut rows {
        let tried = tries.remove(&row.domain).unwrap_or_default();
        leave_alone.push(tried.should_leave_alone(now));
        row.getting_since = tried.getting_since(now);
        row.last_attempt = tried.newest;
    }

    // Each lookup is a TLS handshake with Caddy, so they run side by side.
    if running {
        let mut lookups = JoinSet::new();
        for (index, row) in rows.iter().enumerate().filter(|(index, _)| !leave_alone[*index]) {
            let domain = row.domain.clone();
            lookups.spawn(async move { (index, certificate(&domain).await) });
        }
        while let Some(Ok((index, certificate))) = lookups.join_next().await {
            rows[index].certificate = certificate;
        }
    }

    let server = Arc::new(domain_dns::server_addresses().await);
    let mut lookups = JoinSet::new();
    for (index, row) in rows.iter().enumerate().filter(|(_, row)| row.certificate.is_none()) {
        let (domain, server) = (row.domain.clone(), Arc::clone(&server));
        lookups.spawn(async move { (index, domain_dns::resolves_to(&domain, &server).await) });
    }
    while let Some(Ok((index, points_here))) = lookups.join_next().await {
        rows[index].waiting_for_dns = !points_here;
    }

    // Read last, since the handshakes above make Caddy ask about any Domain it has no
    // certificate for.
    for row in &mut rows {
        row.last_ask = CertificateAsk::recent(&row.domain, 1).await?.into_iter().next();
    }

    Ok(rows)
}

fn row(domain: &str, site: &str, redirect_to: Option<String>) -> DomainRow {
    DomainRow {
        domain: domain.to_owned(),
        site: site.to_owned(),
        redirect_to,
        certificate: None,
        last_attempt: None,
        getting_since: None,
        waiting_for_dns: false,
        last_ask: None,
    }
}

/// Every Domain Caddy has tried to get a certificate for, from its log, read through its
/// whitelisted root script (docs/adr/0006), or nothing when the journal can't be read.
pub async fn tries() -> HashMap<String, Tries> {
    read_log().await.map(|log| certificate_tries(&log)).unwrap_or_default()
}

/// Caddy's certificate log entries from the last 30 days, oldest first, or `None` when the
/// journal can't be read.
async fn read_log() -> Option<String> {
    match Process::new(["sudo", "-n", LOG_SCRIPT])
        .timeout(15.seconds())
        .run()
        .await
    {
        Ok(result) if result.successful() => Some(result.output().into_owned()),
        _ => None,
    }
}

/// The newest lines Caddy logged about one Domain's certificate, newest first, or `None` when
/// the journal can't be read.
pub async fn domain_log(domain: &str, limit: usize) -> Option<Vec<LogLine>> {
    read_log().await.map(|log| log_lines(&log, domain, limit))
}

/// The address Caddy's on-demand TLS asks before it gets a certificate, from the Caddyfile's
/// `on_demand_tls` block.
pub fn ask_url(caddyfile: &str) -> Option<String> {
    caddyfile.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("ask")).then(|| words.next())?.map(str::to_owned)
    })
}

/// What the Console's ask route answered when the Console asked it about a Domain itself, the
/// way Caddy does.
#[derive(Debug, PartialEq, Serialize)]
pub struct AskCheck {
    /// The HTTP status, or `None` when no answer came.
    pub status: Option<u16>,
    /// Why no answer came.
    pub error: Option<String>,
}

/// Asks the Console's ask route about `domain` the way Caddy does, at the address the
/// Caddyfile gives it, so the answer shows anything in front of the route that turns Caddy away.
/// `check=1` keeps the question out of the Domain's list of Caddy's questions.
pub async fn check_ask(ask_url: &str, domain: &str) -> AskCheck {
    if !is_local(ask_url) {
        return AskCheck {
            status: None,
            error: Some("The Caddyfile's ask address isn't on this server, so the Console didn't call it.".to_owned()),
        };
    }

    let response = client::get(ask_url)
        .query([("domain", domain), ("check", "1")])
        .timeout(ASK_TIMEOUT)
        .configure_transport(|transport| {
            transport
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(ASK_TIMEOUT)
        })
        .await;

    match response {
        Ok(response) => AskCheck {
            status: Some(response.status().as_u16()),
            error: None,
        },
        Err(error) => AskCheck {
            status: None,
            error: Some(if error.is_timeout() {
                format!("No answer within {} seconds.", ASK_TIMEOUT.as_secs())
            } else {
                "The connection failed. The Console may not be listening at that address.".to_owned()
            }),
        },
    }
}

/// Whether an address is plain HTTP to this server, as bootstrap writes the ask address.
fn is_local(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(host, _)| host);

    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// Caddy's version, like "v2.8.4", or `None` when it isn't installed.
pub async fn version() -> Option<String> {
    let result = process::run(["caddy", "version"]).await.ok()?;
    let version = result.output();
    let version = version.split_whitespace().next()?;

    (result.successful()
        && version
            .trim_start_matches('v')
            .starts_with(|c: char| c.is_ascii_digit()))
    .then(|| version.to_owned())
}

/// The email Let's Encrypt sends certificate notices to, from Caddy's global options.
pub fn acme_email(caddyfile: &str) -> Option<String> {
    caddyfile.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("email"))
            .then(|| words.next())?
            .map(str::to_owned)
    })
}

/// The certificate Caddy serves for each of `domains`, looked up side by side, in the order given.
pub async fn certificates(domains: Vec<String>) -> Vec<(String, Option<Certificate>)> {
    let mut lookups = JoinSet::new();
    for (index, domain) in domains.iter().enumerate() {
        let domain = domain.clone();
        lookups.spawn(async move { (index, certificate(&domain).await) });
    }
    let mut found: Vec<(String, Option<Certificate>)> = domains.into_iter().map(|domain| (domain, None)).collect();
    while let Some(Ok((index, certificate))) = lookups.join_next().await {
        found[index].1 = certificate;
    }

    found
}

/// The certificate Caddy serves on this server for `domain`, or `None` when it serves none.
pub async fn certificate(domain: &str) -> Option<Certificate> {
    let der = peer_certificate(domain).await?;

    describe(&der, domain, Timestamp::now())
}

async fn peer_certificate(domain: &str) -> Option<Vec<u8>> {
    // ring lacks post-quantum key exchange, which doesn't matter for a handshake over
    // localhost that only reads the certificate, and it is already built into the Console.
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .ok()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
        .with_no_client_auth();
    let name = ServerName::try_from(domain.to_owned()).ok()?;

    let handshake = async {
        let stream = TcpStream::connect(("127.0.0.1", 443)).await.ok()?;
        let stream = TlsConnector::from(Arc::new(config)).connect(name, stream).await.ok()?;
        let (_, connection) = stream.get_ref();

        connection
            .peer_certificates()?
            .first()
            .map(|certificate| certificate.to_vec())
    };

    tokio::time::timeout(TLS_TIMEOUT, handshake).await.ok()?
}

/// What a DER certificate says about `domain` at `now`.
fn describe(der: &[u8], domain: &str, now: Timestamp) -> Option<Certificate> {
    let certificate = X509::from_der(der).ok()?;
    let tbs = &certificate.tbs_certificate;
    let valid_from = tbs.validity.not_before.to_unix_duration().as_secs() as i64;
    let expires = tbs.validity.not_after.to_unix_duration().as_secs() as i64;

    let mut names: Vec<String> = match tbs.get::<SubjectAltName>() {
        Ok(Some((_, alternative_names))) => alternative_names
            .0
            .iter()
            .filter_map(|name| match name {
                GeneralName::DnsName(name) => Some(name.as_str().to_owned()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    if names.is_empty() {
        names.extend(attribute(&tbs.subject.to_string(), "CN"));
    }
    let covers_domain = names.iter().any(|name| covers(name, domain));
    let issuer = tbs.issuer.to_string();

    let left = expires - now.as_second();
    let lifetime = (expires - valid_from).max(1);

    Some(Certificate {
        issuer: attribute(&issuer, "O").or_else(|| attribute(&issuer, "CN")),
        valid_from: Timestamp::from_second(valid_from).ok()?,
        expires: Timestamp::from_second(expires).ok()?,
        covers_domain,
        state: if left <= 0 {
            CertificateState::Expired
        } else if !covers_domain {
            CertificateState::WrongDomain
        } else if left < lifetime / 6 {
            CertificateState::RenewalOverdue
        } else {
            CertificateState::Valid
        },
    })
}

/// One attribute of a name written as "CN=R11,O=Let's Encrypt,C=US".
fn attribute(name: &str, key: &str) -> Option<String> {
    name.split(',')
        .find_map(|part| part.trim().strip_prefix(key)?.strip_prefix('='))
        .map(str::to_owned)
}

/// Whether a certificate name, which may be a wildcard, covers `domain`.
fn covers(name: &str, domain: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if let Some(parent) = name.strip_prefix("*.") {
        return domain.split_once('.').is_some_and(|(_, rest)| rest == parent);
    }

    name == domain
}

/// Accepts whatever certificate Caddy sends, since the point is to read it, not to trust it.
#[derive(Debug)]
struct AnyCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(
            message,
            certificate,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            message,
            certificate,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The newest try Caddy logged at getting a certificate for one Domain.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CertificateAttempt {
    pub at: Timestamp,
    /// Why it failed, or `None` when Caddy got the certificate.
    pub error: Option<String>,
}

/// What Caddy logged about getting one Domain's certificate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tries {
    /// When Caddy last started on it.
    pub started: Option<Timestamp>,
    /// How the newest finished try ended.
    pub newest: Option<CertificateAttempt>,
    /// Whether that try was for a new certificate to replace one Caddy still serves.
    pub is_renewal: bool,
}

impl Tries {
    /// When Caddy started on the certificate it is still getting, if it is.
    pub fn getting_since(&self, now: Timestamp) -> Option<Timestamp> {
        let started = self.started?;
        let is_over = self.newest.as_ref().is_some_and(|newest| newest.at >= started);

        (!is_over && now.as_second() - started.as_second() < OBTAIN_SECONDS).then_some(started)
    }

    /// Whether the newest try failed.
    pub fn failure(&self) -> Option<&CertificateAttempt> {
        self.newest.as_ref().filter(|newest| newest.error.is_some())
    }

    /// Whether a connection to the Domain now would only wait for the try that is running, or
    /// start another one too soon after a failure.
    pub fn should_leave_alone(&self, now: Timestamp) -> bool {
        self.getting_since(now).is_some()
            || (!self.is_renewal
                && self
                    .failure()
                    .is_some_and(|failure| now.as_second() - failure.at.as_second() < HOLD_OFF_SECONDS))
    }
}

/// When Caddy last started on each Domain's certificate and how its newest try ended, from its
/// JSON log entries (one per line, oldest first), as `cwh3-caddy-log` prints them.
pub fn certificate_tries(log: &str) -> HashMap<String, Tries> {
    let mut tries: HashMap<String, Tries> = HashMap::new();
    for entry in log.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        let text = |key: &str| entry.get(key).and_then(Value::as_str);
        let Some(domain) = text("identifier") else {
            continue;
        };
        if !text("logger").is_some_and(|logger| logger.starts_with("tls")) {
            continue;
        }
        let at = entry
            .get("ts")
            .and_then(Value::as_f64)
            .and_then(|seconds| Timestamp::from_microsecond((seconds * 1_000_000.0) as i64).ok());
        let Some(at) = at else {
            continue;
        };
        let error = match text("msg") {
            Some("obtaining certificate") => {
                tries.entry(domain.to_owned()).or_default().started = Some(at);
                continue;
            }
            Some("certificate obtained successfully" | "certificate renewed successfully") => None,
            // One failed challenge (`tls.issuance`) isn't the end of a try: Caddy goes on with the
            // next kind of challenge, then the next issuer.
            _ if text("level") == Some("error")
                && !text("logger").is_some_and(|logger| logger.starts_with("tls.issuance")) =>
            {
                let detail = entry
                    .pointer("/problem/detail")
                    .and_then(Value::as_str)
                    .or_else(|| text("error"));
                let Some(detail) = detail else {
                    continue;
                };
                Some(readable_error(detail))
            }
            _ => continue,
        };

        let is_renewal = text("logger").is_some_and(|logger| logger.starts_with("tls.renew"));
        let entry = tries.entry(domain.to_owned()).or_default();
        entry.newest = Some(CertificateAttempt { at, error });
        entry.is_renewal = is_renewal;
    }

    tries
}

/// One line Caddy logged about a Domain's certificate.
#[derive(Debug, PartialEq, Serialize)]
pub struct LogLine {
    pub at: Timestamp,
    pub level: String,
    pub logger: String,
    pub message: String,
    /// Let's Encrypt's or Caddy's reason, when the line gives one.
    pub error: Option<String>,
}

/// The keys under which Caddy and certmagic name the Domain a log entry is about.
const DOMAIN_KEYS: [&str; 5] = ["identifier", "server_name", "subject", "domain", "sni"];
const DOMAIN_LIST_KEYS: [&str; 3] = ["identifiers", "subjects", "names"];

/// The newest `limit` entries in Caddy's JSON log (one per line, oldest first) that are about
/// `domain`, newest first.
pub fn log_lines(log: &str, domain: &str, limit: usize) -> Vec<LogLine> {
    let mut lines: Vec<LogLine> = log
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| is_about(entry, domain))
        .filter_map(|entry| {
            let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
            let at = entry
                .get("ts")
                .and_then(Value::as_f64)
                .and_then(|seconds| Timestamp::from_microsecond((seconds * 1_000_000.0) as i64).ok())?;
            let error = entry
                .pointer("/problem/detail")
                .and_then(Value::as_str)
                .or_else(|| entry.get("error").and_then(Value::as_str))
                .map(readable_error);

            Some(LogLine {
                at,
                level: text("level").unwrap_or_default(),
                logger: text("logger").unwrap_or_default(),
                message: text("msg").unwrap_or_default(),
                error,
            })
        })
        .collect();
    lines.reverse();
    lines.truncate(limit);

    lines
}

fn is_about(entry: &Value, domain: &str) -> bool {
    let named = |value: &Value| value.as_str().is_some_and(|name| name.eq_ignore_ascii_case(domain));

    DOMAIN_KEYS.iter().any(|key| entry.get(key).is_some_and(named))
        || DOMAIN_LIST_KEYS.iter().any(|key| {
            entry
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|names| names.iter().any(named))
        })
}

/// Drops the status code and ACME error type Caddy puts before Let's Encrypt's own words,
/// like "HTTP 400 urn:ietf:params:acme:error:dns - ", and shortens long details.
fn readable_error(error: &str) -> String {
    let error = error.trim();
    let error = error
        .find("urn:ietf:params:acme:error:")
        .and_then(|start| error[start..].find(" - ").map(|end| &error[start + end + 3..]))
        .unwrap_or(error);
    if error.chars().count() <= MAX_ERROR_CHARS {
        return error.to_owned();
    }

    let mut short: String = error.chars().take(MAX_ERROR_CHARS).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A self-signed test certificate for example.com and *.example.org, issued by
    /// "Test CA", valid from 1797186942 to 1804962942 (90 days).
    const EXAMPLE: &[u8] = include_bytes!("testdata/example-com.der");
    const ISSUED: i64 = 1_797_186_942;
    const EXPIRES: i64 = 1_804_962_942;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    #[test]
    fn a_certificate_is_valid_for_the_names_it_lists() {
        let certificate = describe(EXAMPLE, "example.com", at(ISSUED + 86_400)).unwrap();

        assert_eq!(certificate.issuer.as_deref(), Some("Test CA"));
        assert_eq!(certificate.expires, at(EXPIRES));
        assert_eq!(certificate.state, CertificateState::Valid);
        assert!(describe(EXAMPLE, "www.example.org", at(ISSUED)).unwrap().covers_domain);
        assert!(!describe(EXAMPLE, "a.b.example.org", at(ISSUED)).unwrap().covers_domain);
    }

    #[test]
    fn a_certificate_can_be_for_another_domain_overdue_or_expired() {
        let state = |domain, now| describe(EXAMPLE, domain, at(now)).unwrap().state;

        assert_eq!(state("example.net", ISSUED), CertificateState::WrongDomain);
        assert_eq!(
            state("example.com", EXPIRES - 5 * 86_400),
            CertificateState::RenewalOverdue
        );
        assert_eq!(state("example.com", EXPIRES), CertificateState::Expired);
        assert_eq!(describe(b"not a certificate", "example.com", at(ISSUED)), None);
    }

    #[test]
    fn the_acme_email_is_read_from_caddys_global_options() {
        assert_eq!(
            acme_email("{\n\temail ops@example.com\n}\n").as_deref(),
            Some("ops@example.com")
        );
        assert_eq!(acme_email("example.com {\n}\n"), None);
    }

    const LOG: &str = concat!(
        r#"{"level":"info","ts":1797181200.5,"logger":"tls.obtain","msg":"acquiring lock","identifier":"demo.example.com"}"#,
        "\n",
        r#"{"level":"error","ts":1797181201.0,"logger":"tls.issuance.acme.acme_client","msg":"challenge failed","identifier":"demo.example.com","problem":{"type":"urn:ietf:params:acme:error:dns","detail":"DNS problem: NXDOMAIN looking up A for demo.example.com"}}"#,
        "\n",
        r#"{"level":"error","ts":1797181202.0,"logger":"tls.obtain","msg":"could not get certificate from issuer","identifier":"demo.example.com","error":"HTTP 400 urn:ietf:params:acme:error:dns - DNS problem: NXDOMAIN looking up A for demo.example.com - check that a DNS record exists for this domain"}"#,
        "\n",
        r#"{"level":"error","ts":1797181203.0,"logger":"tls.obtain","msg":"could not get certificate from issuer","identifier":"old.example.com","error":"rate limited"}"#,
        "\n",
        r#"{"level":"info","ts":1797181300.0,"logger":"tls.obtain","msg":"certificate obtained successfully","identifier":"old.example.com"}"#,
        "\n",
        "not json\n",
    );

    #[test]
    fn the_newest_try_for_each_domain_is_kept() {
        let tries = certificate_tries(LOG);

        let demo = tries["demo.example.com"].newest.as_ref().unwrap();
        assert_eq!(
            demo.error.as_deref(),
            Some(
                "DNS problem: NXDOMAIN looking up A for demo.example.com - check that a DNS record exists for this domain"
            )
        );
        assert_eq!(demo.at, Timestamp::from_second(1797181202).unwrap());
        assert_eq!(tries["old.example.com"].newest.as_ref().unwrap().error, None);
        assert_eq!(tries.len(), 2);
    }

    #[test]
    fn a_running_or_just_failed_try_is_left_alone() {
        let started = r#"{"level":"info","ts":1797181200.0,"logger":"tls.obtain","msg":"obtaining certificate","identifier":"demo.example.com"}"#;
        let failed = r#"{"level":"error","ts":1797181210.0,"logger":"tls.obtain","msg":"could not get certificate from issuer","identifier":"demo.example.com","error":"refused"}"#;
        let done = r#"{"level":"info","ts":1797181205.0,"logger":"tls.obtain","msg":"certificate obtained successfully","identifier":"demo.example.com"}"#;
        let tries = |lines: &[&str]| certificate_tries(&lines.join("\n")).remove("demo.example.com").unwrap();

        let running = tries(&[started]);
        assert_eq!(running.getting_since(at(1_797_181_203)), Some(at(1_797_181_200)));
        assert!(running.should_leave_alone(at(1_797_181_203)));
        // Caddy gave up without a word.
        assert_eq!(running.getting_since(at(1_797_181_200 + OBTAIN_SECONDS)), None);

        let failed = tries(&[started, failed]);
        assert_eq!(failed.getting_since(at(1_797_181_211)), None);
        assert!(failed.should_leave_alone(at(1_797_181_211)));
        assert!(!failed.should_leave_alone(at(1_797_181_210 + HOLD_OFF_SECONDS)));

        // Caddy still serves the certificate it couldn't renew, so there's no reason to stay away.
        let renewal = r#"{"level":"error","ts":1797181210.0,"logger":"tls.renew","msg":"could not get certificate from issuer","identifier":"demo.example.com","error":"refused"}"#;
        assert!(!tries(&[renewal]).should_leave_alone(at(1_797_181_211)));

        let done = tries(&[started, done]);
        assert_eq!(done.failure(), None);
        assert!(!done.should_leave_alone(at(1_797_181_206)));
    }

    #[test]
    fn a_domains_log_lines_come_newest_first() {
        let log = concat!(
            r#"{"level":"info","ts":1797181100.0,"logger":"tls.on_demand","msg":"obtaining new certificate","server_name":"demo.example.com"}"#,
            "\n",
            r#"{"level":"info","ts":1797181150.0,"logger":"tls.obtain","msg":"acquiring lock","identifier":"other.example.com"}"#,
            "\n",
            r#"{"level":"info","ts":1797181160.0,"logger":"tls","msg":"certificate expires soon","identifiers":["DEMO.example.com"]}"#,
            "\n",
        );
        let log = format!("{log}{LOG}");

        let lines = log_lines(&log, "demo.example.com", 10);

        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0].message, "could not get certificate from issuer");
        assert_eq!(
            lines[0].error.as_deref(),
            Some(
                "DNS problem: NXDOMAIN looking up A for demo.example.com - check that a DNS record exists for this domain"
            )
        );
        assert_eq!(lines[3].logger, "tls");
        assert_eq!(lines[4].message, "obtaining new certificate");
        assert_eq!(lines[4].error, None);
        assert_eq!(log_lines(&log, "demo.example.com", 2).len(), 2);
    }

    #[test]
    fn the_ask_address_is_read_from_caddys_global_options() {
        let caddyfile =
            "{\n\temail ops@example.com\n\ton_demand_tls {\n\t\task http://127.0.0.1:8001/api/caddy/ask\n\t}\n}\n";

        assert_eq!(
            ask_url(caddyfile).as_deref(),
            Some("http://127.0.0.1:8001/api/caddy/ask")
        );
        assert_eq!(ask_url("example.com {\n}\n"), None);
    }

    #[test]
    fn only_an_ask_address_on_this_server_is_called() {
        assert!(is_local("http://127.0.0.1:8001/api/caddy/ask"));
        assert!(is_local("http://localhost:8001/api/caddy/ask"));
        assert!(!is_local("https://127.0.0.1:8001/api/caddy/ask"));
        assert!(!is_local("http://example.com/api/caddy/ask"));
        assert!(!is_local("http://127.0.0.1.example.com/ask"));
        assert!(!is_local("http://user@example.com:8001/ask"));
    }

    #[test]
    fn long_errors_are_shortened() {
        let error = readable_error(&"x".repeat(1000));

        assert_eq!(error.chars().count(), MAX_ERROR_CHARS + 1);
        assert!(error.ends_with('…'));
    }
}
