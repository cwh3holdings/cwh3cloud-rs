//! Caddy, the web server in front of every Site, and the HTTPS certificates it serves.

use std::sync::Arc;
use std::time::Duration;

use laravel::process;
use laravel::time::Timestamp;
use serde::Serialize;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use tokio_rustls::rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use x509_cert::Certificate as X509;
use x509_cert::der::Decode;
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::GeneralName;

/// How long to wait for Caddy to answer one handshake.
const TLS_TIMEOUT: Duration = Duration::from_secs(3);

/// Whether Caddy's systemd service is running, and since when.
#[derive(Debug, PartialEq, Serialize)]
pub struct Service {
    pub state: String,
    pub since: Option<Timestamp>,
}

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

/// Caddy's systemd state ("active", "failed", ...) and when it last started.
pub async fn service() -> Option<Service> {
    let result = process::run([
        "systemctl",
        "show",
        "caddy.service",
        "--property=ActiveState,ActiveEnterTimestamp,LoadState",
        "--timestamp=unix",
    ])
    .await
    .ok()?;

    parse_service(&result.output())
}

fn parse_service(output: &str) -> Option<Service> {
    let value = |key: &str| {
        output
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    let state = if value("LoadState") == Some("not-found") {
        "missing"
    } else {
        value("ActiveState")?
    };
    let since = value("ActiveEnterTimestamp")
        .and_then(|stamp| stamp.strip_prefix('@')?.parse().ok())
        .and_then(|seconds| Timestamp::from_second(seconds).ok());

    Some(Service {
        state: state.to_owned(),
        since: since.filter(|_| state == "active"),
    })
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
    fn the_service_state_and_acme_email_are_read_from_their_text() {
        let running = parse_service("LoadState=loaded\nActiveState=active\nActiveEnterTimestamp=@1797186942\n");
        assert_eq!(
            running,
            Some(Service {
                state: "active".to_owned(),
                since: Some(at(ISSUED))
            })
        );
        assert_eq!(
            parse_service("LoadState=not-found\nActiveState=inactive\n")
                .unwrap()
                .state,
            "missing"
        );
        assert_eq!(
            parse_service("ActiveState=failed\nActiveEnterTimestamp=@1797186942\n")
                .unwrap()
                .since,
            None
        );

        assert_eq!(
            acme_email("{\n\temail ops@example.com\n}\n").as_deref(),
            Some("ops@example.com")
        );
        assert_eq!(acme_email("example.com {\n}\n"), None);
    }
}
