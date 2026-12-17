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

use crate::models::Site;
use crate::support::domain_dns;

const LOG_SCRIPT: &str = "/opt/cwh3/bin/cwh3-caddy-log";

/// The longest certificate error shown; Let's Encrypt's details can run long.
const MAX_ERROR_CHARS: usize = 400;

/// How long to wait for Caddy to answer one handshake.
const TLS_TIMEOUT: Duration = Duration::from_secs(3);

/// The certificate Caddy serves for one Domain.
#[derive(Debug, PartialEq, Serialize)]
pub struct Certificate {
    pub issuer: Option<String>,
    pub valid_from: Timestamp,
    pub expires: Timestamp,
    pub covers_domain: bool,
    pub state: CertificateState,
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
    /// Whether the Domain has no certificate because its DNS doesn't point at this server yet.
    /// Caddy only asks Let's Encrypt for one once it does (see `handlers::caddy_ask`).
    pub waiting_for_dns: bool,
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

    let mut attempts = logged_attempts().await;
    for row in &mut rows {
        row.last_attempt = attempts.remove(&row.domain);
    }

    // Each lookup is a TLS handshake with Caddy, so they run side by side.
    if running {
        let mut lookups = JoinSet::new();
        for (index, row) in rows.iter().enumerate() {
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

    Ok(rows)
}

fn row(domain: &str, site: &str, redirect_to: Option<String>) -> DomainRow {
    DomainRow {
        domain: domain.to_owned(),
        site: site.to_owned(),
        redirect_to,
        certificate: None,
        last_attempt: None,
        waiting_for_dns: false,
    }
}

/// What Caddy logged about getting certificates, read through its whitelisted root script
/// (docs/adr/0006), or nothing when the journal can't be read.
async fn logged_attempts() -> HashMap<String, CertificateAttempt> {
    match Process::new(["sudo", "-n", LOG_SCRIPT])
        .timeout(15.seconds())
        .run()
        .await
    {
        Ok(result) if result.successful() => certificate_attempts(&result.output()),
        _ => HashMap::new(),
    }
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
#[derive(Debug, PartialEq, Serialize)]
pub struct CertificateAttempt {
    pub at: Timestamp,
    /// Why it failed, or `None` when Caddy got the certificate.
    pub error: Option<String>,
}

/// The newest certificate try for each Domain, from Caddy's JSON log entries (one per
/// line, oldest first), as `cwh3-caddy-log` prints them.
pub fn certificate_attempts(log: &str) -> HashMap<String, CertificateAttempt> {
    let mut attempts = HashMap::new();
    for entry in log.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        let text = |key: &str| entry.get(key).and_then(Value::as_str);
        let Some(domain) = text("identifier") else {
            continue;
        };
        if !text("logger").is_some_and(|logger| logger.starts_with("tls")) {
            continue;
        }
        let error = if text("msg") == Some("certificate obtained successfully") {
            None
        } else if text("level") == Some("error") {
            let detail = entry
                .pointer("/problem/detail")
                .and_then(Value::as_str)
                .or_else(|| text("error"));
            let Some(detail) = detail else {
                continue;
            };
            Some(readable_error(detail))
        } else {
            continue;
        };
        let at = entry
            .get("ts")
            .and_then(Value::as_f64)
            .and_then(|seconds| Timestamp::from_microsecond((seconds * 1_000_000.0) as i64).ok());
        let Some(at) = at else {
            continue;
        };

        attempts.insert(domain.to_owned(), CertificateAttempt { at, error });
    }

    attempts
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
        let attempts = certificate_attempts(LOG);

        let demo = &attempts["demo.example.com"];
        assert_eq!(
            demo.error.as_deref(),
            Some(
                "DNS problem: NXDOMAIN looking up A for demo.example.com - check that a DNS record exists for this domain"
            )
        );
        assert_eq!(demo.at, Timestamp::from_second(1797181202).unwrap());
        assert_eq!(attempts["old.example.com"].error, None);
        assert_eq!(attempts.len(), 2);
    }

    #[test]
    fn long_errors_are_shortened() {
        let error = readable_error(&"x".repeat(1000));

        assert_eq!(error.chars().count(), MAX_ERROR_CHARS + 1);
        assert!(error.ends_with('…'));
    }
}
