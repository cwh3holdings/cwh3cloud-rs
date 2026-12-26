//! How far each of a Site's Domains has come, from its DNS record to answering over HTTPS, and
//! whether what holds it up is only a wait, something a person has to do, or an error. The Site
//! page, the Dashboard, the Domains page, the Certificate page and the MCP server all say it from
//! here.
//!
//! Checking must not get in the way of what it watches:
//!
//! - A Domain isn't looked up before the Site's setup has dealt with its DNS record. The server's
//!   resolver would remember that it doesn't exist, and go on saying so after the record is there.
//! - An HTTPS connection to a Domain without a certificate makes Caddy ask Let's Encrypt for one.
//!   That is welcome once, but not again while Caddy is already at it, nor right after a failure
//!   (see `caddy::Tries::should_leave_alone`).

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use laravel::task;
use laravel::time::Timestamp;
use serde::Serialize;
use tokio::sync::OnceCell;

use crate::models::{AskAnswer, CertificateAsk, DnsNote, DnsOutcome, SetupStatus, Site};
use crate::support::aws::Aws;
use crate::support::caddy::{self, CertificateState, Tries};
use crate::support::domain_check::{self, DomainStatus, Problem};
use crate::support::domain_dns::{self, Lookup};
use crate::support::shared_server;

/// How many Domains are checked at the same time.
const AT_ONCE: usize = 16;

/// How soon a page asks again while a Domain is on its way.
const SOON_SECONDS: u32 = 3;
/// How soon it asks again while a person has something to do, or Caddy tries again by itself.
const LATER_SECONDS: u32 = 10;

/// How long a Domain gets to answer the request that may make Caddy get its certificate. Caddy goes
/// on with it after the Console hangs up, and the page shouldn't wait.
const FIRST_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a new DNS record or a certificate may take before it counts as an error.
const PATIENCE_SECONDS: i64 = 10 * 60;

/// Domains that have answered over HTTPS since the Console started. They have a certificate, so
/// checking one makes Caddy ask for nothing, and there's no need to read its log first.
static ANSWERED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// Where one Domain is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DomainProgress {
    #[serde(flatten)]
    pub check: DomainStatus,
    pub stage: Stage,
    pub tone: Tone,
    /// The step the Domain is at.
    pub step: Step,
    /// The stage in a few words.
    pub label: String,
    /// What is happening, or what is wrong and what to do about it.
    pub detail: Option<String>,
    /// When what `detail` says started or last happened, when that is known.
    pub since: Option<Timestamp>,
    /// The DNS record a person has to add or change.
    pub record: Option<DnsRecord>,
    /// How many seconds a page showing this should wait before it asks again. `None` once nothing
    /// is expected to change by itself.
    pub check_again: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    AddingRecord,
    WaitingForDns,
    NeedsRecord,
    PointsElsewhere,
    RecordInTheWay,
    DnsFailed,
    SettingUp,
    SetupFailed,
    GettingCertificate,
    CertificateFailed,
    CertificateBroken,
    WaitingForDeployment,
    NotAnswering,
    /// The Site was taken offline, so its Domains aren't checked.
    Offline,
    Answering,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// It is on its way by itself.
    Progress,
    /// Nothing is broken, but it waits for a person.
    Attention,
    Error,
    Ok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Dns,
    Certificate,
    Site,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DnsRecord {
    pub kind: &'static str,
    pub name: String,
    /// The Shared Server's address, or `None` when the Console doesn't know it.
    pub value: Option<String>,
}

/// The Domains that serve the Site and those that redirect to its main one, in the Site's order.
pub async fn of(site: &Site) -> laravel::Result<Vec<DomainProgress>> {
    let domains = site.all_domains().map(|domain| (site, domain)).collect();

    check(domains).await
}

/// The Domains that serve each Site, by Domain, all checked side by side.
pub async fn serving(sites: &[Site]) -> laravel::Result<HashMap<String, DomainProgress>> {
    let domains = sites
        .iter()
        .flat_map(|site| {
            std::iter::once(&site.domain)
                .chain(&site.aliases.0)
                .map(move |domain| (site, domain.as_str()))
        })
        .collect();

    Ok(check(domains)
        .await?
        .into_iter()
        .map(|progress| (progress.check.domain.clone(), progress))
        .collect())
}

/// Only this one of the Site's Domains.
pub async fn of_domain(site: &Site, domain: &str) -> laravel::Result<Vec<DomainProgress>> {
    check(vec![(site, domain)]).await
}

async fn check(domains: Vec<(&Site, &str)>) -> laravel::Result<Vec<DomainProgress>> {
    let shared = Shared::default();
    let domains: Vec<_> = domains.into_iter().filter(|(_, domain)| !domain.is_empty()).collect();

    // They stay in this task because the HTTP client needs the application context, which a Tokio
    // task loses.
    task::map(&domains, AT_ONCE, async |(site, domain)| {
        check_one(site, domain, &shared).await
    })
    .await
}

/// What the checks of one page need once, read when the first of them does.
#[derive(Default)]
struct Shared {
    addresses: OnceCell<Vec<IpAddr>>,
    tries: OnceCell<HashMap<String, Tries>>,
}

async fn check_one(site: &Site, domain: &str, shared: &Shared) -> laravel::Result<DomainProgress> {
    if site.is_offline() {
        let mut progress = say(
            Stage::Offline,
            Tone::Attention,
            Step::Site,
            "Offline",
            Some("The Site was taken offline, so visitors see a short note.".to_owned()),
        );
        progress.check = no_answer(domain, None);
        progress.check_again = None;
        return Ok(progress);
    }
    let mut facts = Facts {
        domain,
        redirects: site.redirect_domains.0.iter().any(|redirect| redirect == domain),
        is_being_set_up: site.is_being_set_up(),
        setup_failed: site.setup_status == Some(SetupStatus::Failed),
        is_deploying: false,
        has_release: site.live_release.is_some(),
        note: site.dns_notes.0.get(domain),
        looks_up: true,
        check: no_answer(domain, None),
        dns: Lookup::Failed,
        points_here: false,
        elsewhere: Vec::new(),
        server_ip: None,
        tries: Tries::default(),
        allowed_since: None,
        caddy_running: true,
        certificate: None,
    };

    // Only while the Console can add the record itself. Without its AWS key, setup adds nothing.
    if site.waits_for_dns_record(domain) && !has_answered(domain) && Aws::from_config().is_some() {
        facts.looks_up = false;
        return Ok(decide(&facts, Timestamp::now()));
    }

    if has_answered(domain) {
        facts.check = domain_check::check_one(domain.to_owned(), Vec::new(), domain_check::TIMEOUT).await;
    }
    if facts.check.status.is_none() {
        look_closer(&mut facts, shared).await?;
    }

    set_answered(domain, facts.check.status.is_some());
    if !facts.is_up() {
        facts.is_deploying = site.is_busy().await? && !facts.is_being_set_up;
        facts.server_ip = shared_server::public_ipv4().await;
    }

    Ok(decide(&facts, Timestamp::now()))
}

/// Finds out where a Domain that isn't known to answer is, asking it for `/up` only when that
/// can't get in Caddy's way.
async fn look_closer(facts: &mut Facts<'_>, shared: &Shared) -> laravel::Result<()> {
    let domain = facts.domain;
    let server = shared.addresses.get_or_init(domain_dns::server_addresses).await;
    facts.dns = domain_dns::lookup(domain, server).await;
    facts.points_here = domain_dns::all_ours(facts.dns.addresses(), server);
    facts.elsewhere = facts
        .dns
        .addresses()
        .iter()
        .filter(|address| !server.contains(address))
        .copied()
        .collect();

    if !facts.points_here {
        // Something else may answer for it, such as a proxy in front of this server.
        facts.check =
            domain_check::check_one(domain.to_owned(), facts.dns.addresses().to_vec(), domain_check::TIMEOUT).await;
        return Ok(());
    }

    if let Some(tries) = shared.tries.get_or_init(caddy::tries).await.get(domain) {
        facts.tries = tries.clone();
    }
    if facts.tries.should_leave_alone(Timestamp::now()) {
        return Ok(());
    }
    // Until the server has set the Domain up, Caddy can't answer for it.
    if facts.is_being_set_up {
        return Ok(());
    }

    facts.check = domain_check::check_one(domain.to_owned(), facts.dns.addresses().to_vec(), FIRST_TIMEOUT).await;
    if facts.check.status.is_some() {
        return Ok(());
    }

    facts.caddy_running = shared_server::unit_status("caddy.service")
        .await
        .is_none_or(|service| service.state == "active");
    // The request may just have made Caddy start on the certificate.
    if let Some(tries) = caddy::tries().await.remove(domain) {
        facts.tries = tries;
    }
    if facts.caddy_running && facts.tries.getting_since(Timestamp::now()).is_none() && facts.tries.failure().is_none() {
        facts.certificate = caddy::certificate(domain).await.map(|certificate| certificate.state);
    }
    facts.allowed_since = CertificateAsk::recent(domain, 1)
        .await?
        .into_iter()
        .next()
        .filter(|ask| ask.answer == AskAnswer::Allowed)
        .map(|ask| ask.created_at);

    Ok(())
}

fn has_answered(domain: &str) -> bool {
    ANSWERED.lock().is_ok_and(|answered| answered.contains(domain))
}

fn set_answered(domain: &str, answers: bool) {
    if let Ok(mut answered) = ANSWERED.lock() {
        if answers {
            answered.insert(domain.to_owned());
        } else {
            answered.remove(domain);
        }
    }
}

fn no_answer(domain: &str, problem: Option<Problem>) -> DomainStatus {
    DomainStatus {
        domain: domain.to_owned(),
        up: false,
        status: None,
        milliseconds: None,
        problem,
    }
}

/// Everything known about a Domain that says where it is.
struct Facts<'a> {
    domain: &'a str,
    /// Whether it only redirects to the Site's main Domain.
    redirects: bool,
    is_being_set_up: bool,
    setup_failed: bool,
    is_deploying: bool,
    has_release: bool,
    note: Option<&'a DnsNote>,
    /// Whether it was looked up at all.
    looks_up: bool,
    check: DomainStatus,
    dns: Lookup,
    points_here: bool,
    /// The addresses it has that aren't this server's.
    elsewhere: Vec<IpAddr>,
    server_ip: Option<String>,
    tries: Tries,
    /// Since when the Console has let Caddy get the certificate.
    allowed_since: Option<Timestamp>,
    caddy_running: bool,
    /// The certificate Caddy serves for it, when one was looked for.
    certificate: Option<CertificateState>,
}

impl Facts<'_> {
    fn is_up(&self) -> bool {
        self.check.up || (self.redirects && self.check.status.is_some_and(|status| (300..400).contains(&status)))
    }
}

/// Where the Domain is and what to say about it.
fn decide(facts: &Facts, now: Timestamp) -> DomainProgress {
    let mut progress = if facts.is_up() {
        let label = match facts.check.milliseconds {
            _ if facts.redirects => "Redirects".to_owned(),
            Some(milliseconds) => format!("{milliseconds} ms"),
            None => "Up".to_owned(),
        };
        say(Stage::Answering, Tone::Ok, Step::Site, &label, None)
    } else if let Some(status) = facts.check.status {
        answered_wrong(facts, status)
    } else if !facts.looks_up {
        say(
            Stage::AddingRecord,
            Tone::Progress,
            Step::Dns,
            "Adding DNS record",
            Some("The Site's setup adds this Domain's DNS record in Route 53 first, and waits until Route 53's DNS servers have it.".to_owned()),
        )
    } else if !facts.points_here {
        waiting_for_dns(facts, now)
    } else {
        waiting_for_certificate(facts, now)
    };

    progress.check = facts.check.clone();
    if matches!(progress.stage, Stage::NeedsRecord | Stage::PointsElsewhere) {
        progress.record = Some(DnsRecord {
            kind: "A",
            name: facts.domain.to_owned(),
            value: facts.server_ip.clone(),
        });
    }
    progress
}

fn say(stage: Stage, tone: Tone, step: Step, label: &str, detail: Option<String>) -> DomainProgress {
    DomainProgress {
        check: no_answer("", None),
        stage,
        tone,
        step,
        label: label.to_owned(),
        detail,
        since: None,
        record: None,
        check_again: match (stage, tone) {
            (Stage::CertificateFailed, _) | (_, Tone::Attention) => Some(LATER_SECONDS),
            (_, Tone::Progress) => Some(SOON_SECONDS),
            _ => None,
        },
    }
}

/// An HTTP answer means that DNS, the connection and the certificate all work, because the check
/// verifies the certificate.
fn answered_wrong(facts: &Facts, status: u16) -> DomainProgress {
    if facts.is_deploying {
        return say(
            Stage::WaitingForDeployment,
            Tone::Progress,
            Step::Site,
            "Deployment running",
            Some("HTTPS works. A Deployment is running, and the Site is checked again until it is done.".to_owned()),
        );
    }
    if facts.is_being_set_up {
        return setting_up();
    }
    if !facts.has_release {
        return say(
            Stage::WaitingForDeployment,
            Tone::Attention,
            Step::Site,
            "Nothing deployed yet",
            Some("HTTPS works. The Site answers here once its first Deployment has succeeded.".to_owned()),
        );
    }

    let detail = match status {
        300..400 => "HTTPS works, but /up redirected instead of answering.".to_owned(),
        503 => "HTTPS works, but the Site's app didn't answer, or answered 503 itself. Caddy answers 503 when the app isn't running.".to_owned(),
        500.. => format!("HTTPS works, but the Site's app answered /up with an error ({status})."),
        _ => format!("HTTPS works, but the Site's app answered /up with {status} instead of OK."),
    };
    say(
        Stage::NotAnswering,
        Tone::Error,
        Step::Site,
        &format!("Answers {status}"),
        Some(detail),
    )
}

fn waiting_for_dns(facts: &Facts, now: Timestamp) -> DomainProgress {
    let outcome = facts.note.map(|note| note.outcome);
    let reason = facts.note.and_then(|note| note.reason.as_deref());

    if outcome == Some(DnsOutcome::InUse) {
        return say(
            Stage::RecordInTheWay,
            Tone::Error,
            Step::Dns,
            "Another DNS record is in the way",
            Some(format!(
                "{} Then press Try again on the Site's page.",
                reason.unwrap_or("Another DNS record already uses this name.")
            )),
        );
    }

    match &facts.dns {
        Lookup::Found(addresses) => {
            let list: Vec<String> = facts.elsewhere.iter().map(ToString::to_string).collect();
            let list = list.join(", ");
            let detail = if facts.elsewhere.len() < addresses.len() {
                format!(
                    "DNS sends this Domain here and also to {list}. It can't get its certificate until the record below is its only A or AAAA record. After that, the rest happens by itself."
                )
            } else {
                format!(
                    "DNS sends this Domain to {list}, not to this server. Change its record to the one below, and the rest happens by itself."
                )
            };
            say(
                Stage::PointsElsewhere,
                Tone::Attention,
                Step::Dns,
                "Points somewhere else",
                Some(detail),
            )
        }
        Lookup::Failed => say(
            Stage::DnsFailed,
            Tone::Attention,
            Step::Dns,
            "DNS didn't answer",
            Some("This server couldn't look the Domain up just now, so nothing more is known. It keeps trying while this page is open.".to_owned()),
        ),
        Lookup::NotFound => match (outcome, facts.note) {
            (Some(DnsOutcome::Added | DnsOutcome::AlreadyThere), Some(note)) => {
                let is_late = now.as_second() - note.at.as_second() > PATIENCE_SECONDS;
                let mut progress = if is_late {
                    say(
                        Stage::WaitingForDns,
                        Tone::Error,
                        Step::Dns,
                        "DNS record not found",
                        Some("Route 53 had this Domain's record when the Site was set up, but looking the Domain up finds nothing. Check that the record is still in Route 53, and that the domain's nameservers, set where it was registered, are the ones its hosted zone lists.".to_owned()),
                    )
                } else {
                    say(
                        Stage::WaitingForDns,
                        Tone::Progress,
                        Step::Dns,
                        "Waiting for DNS",
                        Some("Route 53 has this Domain's record. Its certificate comes next, once a lookup finds the record.".to_owned()),
                    )
                };
                progress.since = Some(note.at);
                progress
            }
            (None, None) if facts.setup_failed => setup_failed(Step::Dns),
            _ => {
                let why = match outcome {
                    Some(DnsOutcome::NoKey) => "The Console has no AWS key, so it couldn't add this record itself.".to_owned(),
                    Some(DnsOutcome::NoZone) => "No Route 53 hosted zone holds this Domain, so the Console couldn't add its record.".to_owned(),
                    Some(DnsOutcome::Failed) => format!(
                        "The Console couldn't add the record in Route 53. {}",
                        reason.unwrap_or_default()
                    )
                    .trim_end()
                    .to_owned(),
                    _ => "Looking this Domain up finds no address.".to_owned(),
                };
                say(
                    Stage::NeedsRecord,
                    Tone::Attention,
                    Step::Dns,
                    "Needs a DNS record",
                    Some(format!(
                        "{why} Add the record below where its DNS is kept. Once it's there, the rest happens by itself."
                    )),
                )
            }
        },
    }
}

fn waiting_for_certificate(facts: &Facts, now: Timestamp) -> DomainProgress {
    if !facts.caddy_running {
        return say(
            Stage::NotAnswering,
            Tone::Error,
            Step::Certificate,
            "Caddy isn't running",
            Some("DNS points here, but the web server isn't running, so no Site can be reached.".to_owned()),
        );
    }

    if let Some(started) = facts.tries.getting_since(now) {
        let mut progress = say(
            Stage::GettingCertificate,
            Tone::Progress,
            Step::Certificate,
            "Getting its certificate",
            Some("DNS points here, and Caddy has asked for this Domain's HTTPS certificate.".to_owned()),
        );
        progress.since = Some(started);
        return progress;
    }
    if let Some(certificate) = &facts.certificate {
        return with_certificate(facts, certificate);
    }
    if let Some(failure) = facts.tries.failure() {
        let mut progress = say(
            Stage::CertificateFailed,
            Tone::Error,
            Step::Certificate,
            "Couldn't get its certificate",
            Some(format!(
                "DNS points here, but the certificate was refused: {} It is tried again at an HTTPS visit, or when you press Check again on its Certificate page.",
                sentence(failure.error.as_deref().unwrap_or_default())
            )),
        );
        progress.since = Some(failure.at);
        return progress;
    }
    if facts.is_being_set_up {
        return setting_up();
    }
    if facts.setup_failed {
        return setup_failed(Step::Certificate);
    }
    if facts
        .allowed_since
        .is_some_and(|since| now.as_second() - since.as_second() > PATIENCE_SECONDS)
    {
        let mut progress = say(
            Stage::CertificateFailed,
            Tone::Error,
            Step::Certificate,
            "No certificate yet",
            Some("DNS points here and the Console lets Caddy get the certificate, but none has come and Caddy logged no reason. Its Certificate page shows every check.".to_owned()),
        );
        progress.since = facts.allowed_since;
        return progress;
    }

    say(
        Stage::GettingCertificate,
        Tone::Progress,
        Step::Certificate,
        "Getting its certificate",
        Some("DNS points here. The next step is its HTTPS certificate, which Caddy gets by itself.".to_owned()),
    )
}

/// Caddy has a certificate for the Domain, so what failed is the certificate itself or the way in.
fn with_certificate(facts: &Facts, certificate: &CertificateState) -> DomainProgress {
    let (stage, step, label, detail) = match certificate {
        CertificateState::Expired => (
            Stage::CertificateBroken,
            Step::Certificate,
            "Certificate expired",
            "Browsers refuse this Domain, because its certificate has expired. Its Certificate page shows why it wasn't renewed.",
        ),
        CertificateState::WrongDomain => (
            Stage::CertificateBroken,
            Step::Certificate,
            "Wrong certificate",
            "Browsers refuse this Domain, because Caddy serves it a certificate for another name.",
        ),
        CertificateState::Valid | CertificateState::RenewalOverdue => (
            Stage::NotAnswering,
            Step::Site,
            "Not answering",
            match facts.check.problem {
                Some(Problem::NoConnection) => {
                    "It has a certificate, but this server's own address didn't accept a connection on port 443. Check that the server's firewall (Networking in Lightsail) allows HTTPS."
                }
                Some(Problem::Timeout) => "It has a certificate, but no answer came in time.",
                _ => "It has a certificate, but the HTTPS request to it failed.",
            },
        ),
    };

    say(stage, Tone::Error, step, label, Some(detail.to_owned()))
}

fn setting_up() -> DomainProgress {
    say(
        Stage::SettingUp,
        Tone::Progress,
        Step::Certificate,
        "Setting up",
        Some("DNS points here. The server is setting the Site up, and then gets this Domain's certificate.".to_owned()),
    )
}

fn setup_failed(step: Step) -> DomainProgress {
    say(
        Stage::SetupFailed,
        Tone::Error,
        step,
        "Setup failed",
        Some(
            "The Site's setup stopped before this Domain was ready. The Site's page shows why, with a Try again button."
                .to_owned(),
        ),
    )
}

/// Someone else's words, ending like a sentence.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.ends_with(['.', '!', '?', '…']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::caddy::CertificateAttempt;

    const NOW: i64 = 1_798_000_000;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    fn note(outcome: DnsOutcome, reason: Option<&str>, seconds_ago: i64) -> DnsNote {
        DnsNote {
            outcome,
            reason: reason.map(str::to_owned),
            at: at(NOW - seconds_ago),
        }
    }

    /// A Domain that has been set up, has a live Release, and doesn't answer.
    fn facts() -> Facts<'static> {
        Facts {
            domain: "demo.example.com",
            redirects: false,
            is_being_set_up: false,
            setup_failed: false,
            is_deploying: false,
            has_release: true,
            note: None,
            looks_up: true,
            check: no_answer("demo.example.com", None),
            dns: Lookup::NotFound,
            points_here: false,
            elsewhere: Vec::new(),
            server_ip: Some("192.0.2.10".to_owned()),
            tries: Tries::default(),
            allowed_since: None,
            caddy_running: true,
            certificate: None,
        }
    }

    fn points_here() -> Facts<'static> {
        Facts {
            dns: Lookup::Found(vec!["192.0.2.10".parse().unwrap()]),
            points_here: true,
            ..facts()
        }
    }

    fn answers(status: u16) -> Facts<'static> {
        let mut facts = points_here();
        facts.check.status = Some(status);
        facts.check.up = status == 200;
        facts.check.milliseconds = Some(12);
        facts
    }

    fn told(facts: &Facts) -> (Stage, Tone, Option<u32>) {
        let progress = decide(facts, at(NOW));
        (progress.stage, progress.tone, progress.check_again)
    }

    #[test]
    fn a_domain_on_its_way_is_progress_and_never_an_error() {
        let added = note(DnsOutcome::Added, None, 5);
        let getting = Tries {
            started: Some(at(NOW - 4)),
            newest: None,
            is_renewal: false,
        };

        let stages = [
            Facts {
                is_being_set_up: true,
                looks_up: false,
                ..facts()
            },
            Facts {
                note: Some(&added),
                ..facts()
            },
            Facts {
                is_being_set_up: true,
                ..points_here()
            },
            points_here(),
            Facts {
                tries: getting,
                ..points_here()
            },
            Facts {
                is_deploying: true,
                has_release: false,
                ..answers(503)
            },
        ]
        .map(|facts| told(&facts));

        assert_eq!(
            stages,
            [
                Stage::AddingRecord,
                Stage::WaitingForDns,
                Stage::SettingUp,
                Stage::GettingCertificate,
                Stage::GettingCertificate,
                Stage::WaitingForDeployment,
            ]
            .map(|stage| (stage, Tone::Progress, Some(SOON_SECONDS)))
        );
    }

    #[test]
    fn a_certificate_counts_as_asked_for_only_once_caddy_started_on_it() {
        let waiting = decide(&points_here(), at(NOW));
        assert!(!waiting.detail.unwrap().contains("has asked"));
        assert_eq!(waiting.since, None);

        let getting = decide(
            &Facts {
                tries: Tries {
                    started: Some(at(NOW - 4)),
                    newest: None,
                    is_renewal: false,
                },
                ..points_here()
            },
            at(NOW),
        );
        assert!(getting.detail.unwrap().contains("has asked"));
        assert_eq!(getting.since, Some(at(NOW - 4)));
    }

    #[test]
    fn a_person_is_asked_for_a_record_only_when_the_console_couldnt_add_it() {
        for outcome in [DnsOutcome::NoKey, DnsOutcome::NoZone, DnsOutcome::Failed] {
            let note = note(outcome, Some("Access denied."), 5);
            let progress = decide(
                &Facts {
                    note: Some(&note),
                    ..facts()
                },
                at(NOW),
            );

            assert_eq!((progress.stage, progress.tone), (Stage::NeedsRecord, Tone::Attention));
            assert_eq!(
                progress.record,
                Some(DnsRecord {
                    kind: "A",
                    name: "demo.example.com".to_owned(),
                    value: Some("192.0.2.10".to_owned()),
                })
            );
            assert_eq!(progress.check_again, Some(LATER_SECONDS));
        }

        let added = note(DnsOutcome::Added, None, 5);
        assert_eq!(
            decide(
                &Facts {
                    note: Some(&added),
                    ..facts()
                },
                at(NOW)
            )
            .record,
            None
        );
    }

    #[test]
    fn a_record_that_never_shows_up_becomes_an_error() {
        let added = note(DnsOutcome::Added, None, PATIENCE_SECONDS + 1);

        assert_eq!(
            told(&Facts {
                note: Some(&added),
                ..facts()
            }),
            (Stage::WaitingForDns, Tone::Error, None)
        );
    }

    #[test]
    fn dns_that_points_elsewhere_says_where_and_gives_the_record() {
        let progress = decide(
            &Facts {
                dns: Lookup::Found(vec!["198.51.100.7".parse().unwrap()]),
                elsewhere: vec!["198.51.100.7".parse().unwrap()],
                ..facts()
            },
            at(NOW),
        );

        assert_eq!(
            (progress.stage, progress.tone),
            (Stage::PointsElsewhere, Tone::Attention)
        );
        assert!(progress.detail.unwrap().contains("198.51.100.7"));
        assert!(progress.record.is_some());

        let in_use = note(DnsOutcome::InUse, Some("Remove it first."), 5);
        let progress = decide(
            &Facts {
                note: Some(&in_use),
                setup_failed: true,
                dns: Lookup::Found(vec!["198.51.100.7".parse().unwrap()]),
                ..facts()
            },
            at(NOW),
        );
        assert_eq!((progress.stage, progress.tone), (Stage::RecordInTheWay, Tone::Error));
        assert!(progress.detail.unwrap().starts_with("Remove it first."));
    }

    #[test]
    fn a_refused_certificate_is_an_error_with_the_reason() {
        let failed = |started: i64, ended: i64| Tries {
            started: Some(at(NOW - started)),
            newest: Some(CertificateAttempt {
                at: at(NOW - ended),
                error: Some("CAA record forbids issuance".to_owned()),
            }),
            is_renewal: false,
        };

        let progress = decide(
            &Facts {
                tries: failed(20, 10),
                ..points_here()
            },
            at(NOW),
        );
        assert_eq!((progress.stage, progress.tone), (Stage::CertificateFailed, Tone::Error));
        assert!(progress.detail.unwrap().contains("CAA record forbids issuance."));
        assert_eq!(progress.check_again, Some(LATER_SECONDS));

        // Caddy is trying again.
        assert_eq!(
            told(&Facts {
                tries: failed(5, 60),
                ..points_here()
            })
            .0,
            Stage::GettingCertificate
        );
    }

    #[test]
    fn a_certificate_that_never_comes_becomes_an_error() {
        let allowed = |ago| Facts {
            allowed_since: Some(at(NOW - ago)),
            ..points_here()
        };

        assert_eq!(told(&allowed(30)).1, Tone::Progress);
        assert_eq!(told(&allowed(PATIENCE_SECONDS + 1)).1, Tone::Error);
    }

    #[test]
    fn a_working_domain_is_settled() {
        assert_eq!(told(&answers(200)), (Stage::Answering, Tone::Ok, None));

        let redirect = Facts {
            redirects: true,
            ..answers(308)
        };
        assert_eq!(told(&redirect), (Stage::Answering, Tone::Ok, None));
        assert_eq!(decide(&redirect, at(NOW)).label, "Redirects");
    }

    #[test]
    fn a_site_that_answers_wrong_is_an_error_and_an_empty_one_isnt() {
        assert_eq!(told(&answers(500)), (Stage::NotAnswering, Tone::Error, None));
        assert_eq!(told(&answers(308)).1, Tone::Error);
        assert_eq!(
            told(&Facts {
                has_release: false,
                ..answers(503)
            })
            .1,
            Tone::Attention
        );
    }

    #[test]
    fn what_stops_a_domain_with_dns_here_is_an_error() {
        for (facts, stage) in [
            (
                Facts {
                    caddy_running: false,
                    ..points_here()
                },
                Stage::NotAnswering,
            ),
            (
                Facts {
                    setup_failed: true,
                    ..points_here()
                },
                Stage::SetupFailed,
            ),
            (
                Facts {
                    certificate: Some(CertificateState::Expired),
                    ..points_here()
                },
                Stage::CertificateBroken,
            ),
            (
                Facts {
                    certificate: Some(CertificateState::Valid),
                    ..points_here()
                },
                Stage::NotAnswering,
            ),
        ] {
            assert_eq!(told(&facts), (stage, Tone::Error, None));
        }
    }
}
