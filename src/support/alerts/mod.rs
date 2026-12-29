//! Alerts: checks the Shared Server and every Site each minute, and emails the Console's owner
//! when something is wrong, once a day while it stays wrong, and when it's over.
//!
//! The Console's scheduler runs this, not its queue worker, so a stuck queue can't hold it up. What
//! it found is kept in a file (`ALERTS_STATE_PATH`), not in Postgres, and so is where to send alerts,
//! so that it can still say that Postgres is down.

mod checks;
mod state;

use std::collections::BTreeSet;

use laravel::crypt;
use laravel::db::Json;
use laravel::http::client;
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::config::services::Alerts as AlertsConfig;
use crate::jobs::SetUpSiteEmail;
use crate::models::{AlertSettings, SetupStatus, Site};
use crate::support::aws::{Aws, Refusal};
use crate::support::site_email::{self, SendingDomain, SiteEmail};
use crate::support::{postgres, shared_server};

pub use checks::Limits;
pub use state::{Finding, State, Tracked, Update};

/// After an email couldn't be sent, how long to wait before trying again.
const RETRY_SENDING_SECONDS: i64 = 300;
/// How often to ask Amazon SES whether the sender still works, while it does.
const CHECK_SENDER_SECONDS: i64 = 900;

/// Where alerts go, as the scheduler last read it from the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub email: String,
    pub from_address: String,
    /// The outside service's address that is asked for each minute, so it notices when the
    /// whole server is down.
    pub outside_check_url: Option<String>,
    #[serde(default)]
    pub sender: Option<Sender>,
}

/// The key of the Console's own Email Service, with its secret encrypted, since this is kept in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    key_id: String,
    encrypted_secret: String,
}

impl Sender {
    /// The Console's saved key, or `None` until its Email Service has been set up.
    pub async fn current() -> laravel::Result<Option<Self>> {
        let Some(console) = console().await? else {
            return Ok(None);
        };
        let (Some(key_id), Some(secret)) = (&console.email_key_id, &console.email_secret) else {
            return Ok(None);
        };
        Ok(Some(Self {
            key_id: key_id.clone(),
            encrypted_secret: crypt::encrypt_string(secret)?,
        }))
    }
}

/// The address alerts come from: `alerts@` the domain the Console's Email Service was set up with, or
/// will be.
pub async fn from_address() -> laravel::Result<Option<String>> {
    if let Some(domain) = email_domain().await? {
        return Ok(Some(address_at(&domain)));
    }
    let Some(console) = shared_server::console_domain() else {
        return Ok(None);
    };
    Ok(Some(address_at(&site_email::sending_domain(&console).await)))
}

/// The domain the Console's Email Service was set up with, which its key may send from.
async fn email_domain() -> laravel::Result<Option<String>> {
    Ok(console()
        .await?
        .and_then(|console| console.email_domains.0.first().cloned()))
}

async fn console() -> laravel::Result<Option<Site>> {
    Site::first_where(Site::name.eq(Site::CONSOLE)).await
}

/// The domains Amazon SES has verified for the Sites' email, so alerts can come from any of them
/// without a new DNS record. Empty when SES can't be asked.
pub async fn verified_domains() -> laravel::Result<Vec<String>> {
    let Some(aws) = Aws::from_config() else {
        return Ok(Vec::new());
    };
    let ses = SiteEmail::new(aws);
    let domains: BTreeSet<String> = Site::all()
        .await?
        .into_iter()
        .flat_map(|site| site.email_domains.0)
        .collect();
    let mut verified = Vec::new();
    for domain in domains {
        if matches!(ses.identity(&domain).await, Ok(Some(identity)) if identity.verified) {
            verified.push(domain);
        }
    }

    Ok(verified)
}

/// Makes alerts come from `alerts@` this domain: sets the Console's Email Service up with it, which
/// adds the domain to Amazon SES, and its DKIM records to Route 53 when that holds it.
pub async fn send_from(console: &mut Site, domain: &str) -> laravel::Result<()> {
    update!(console {
        email_domains: Json(vec![domain.to_owned()]),
    })
    .await?;
    SetUpSiteEmail::queue(console).await
}

/// Whether alerts can really be sent, and if not, what is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SenderState {
    /// The Console has no AWS key.
    NoAwsKey,
    /// The Console's Email Service isn't set up.
    NotSetUp,
    /// The Console's Email Service is being set up.
    SettingUp,
    /// Setting up the Console's Email Service failed, so its key may not send from the domain.
    SetupFailed,
    /// Amazon SES hasn't verified the domain, so it refuses to send from it.
    Unverified(SendingDomain),
    /// Amazon SES couldn't be asked. Holds why.
    Unknown { reason: String },
    /// Amazon SES has verified the domain and the Console has a key that may send from it.
    Ready,
}

/// Asks Amazon SES whether alerts can be sent.
pub async fn sender_state() -> laravel::Result<SenderState> {
    let Some(aws) = Aws::from_config() else {
        return Ok(SenderState::NoAwsKey);
    };
    match console().await?.and_then(|console| console.email_status) {
        Some(SetupStatus::Queued | SetupStatus::Running) => return Ok(SenderState::SettingUp),
        Some(SetupStatus::Failed) => return Ok(SenderState::SetupFailed),
        _ => {}
    }
    let (Some(_), Some(domain)) = (Sender::current().await?, email_domain().await?) else {
        return Ok(SenderState::NotSetUp);
    };
    Ok(match SiteEmail::new(aws).identity(&domain).await {
        Ok(Some(identity)) if identity.verified => SenderState::Ready,
        // Taken out of SES since, so the setup has to add it again.
        Ok(None) => SenderState::NotSetUp,
        Ok(identity) => SenderState::Unverified(SendingDomain::new(domain, identity).await),
        Err(refusal) => SenderState::Unknown {
            reason: refusal.message,
        },
    })
}

/// The address alerts come from at this domain.
pub fn address_at(domain: &str) -> String {
    format!("alerts@{domain}")
}

fn state_path() -> String {
    laravel::config().section::<AlertsConfig>().state_path.clone()
}

/// What the last run of the checks found.
pub async fn state() -> State {
    state::load(&state_path()).await
}

/// The alerts that are open now, oldest first, for the Dashboard and agents.
pub async fn open() -> Vec<Tracked> {
    state().await.open().cloned().collect()
}

/// Runs every check that is due, then sends what there is to say.
pub async fn run() -> laravel::Result<()> {
    let path = state_path();
    let mut state = state::load(&path).await;
    let now = Timestamp::now().as_second();

    let has_database = postgres::answers().await;
    if has_database {
        let destination = destination().await?;
        if from(state.destination.as_ref()) != from(destination.as_ref()) {
            // What went wrong with the old sender says nothing about the new one.
            state.sender_is_broken = false;
            state.send_error = None;
            state.send_failed_at = None;
            state.slow_checks.remove("sender");
        }
        state.destination = destination;
        check_sender(&mut state, now).await?;
    }
    let findings = checks::run(&mut state, has_database, now).await;
    state.apply(findings, now);
    deliver(&mut state, now).await;
    // Saved before the outside check, which can take a while to answer.
    state::save(&path, &state).await?;
    tell_outside_check(&state).await;

    Ok(())
}

fn from(destination: Option<&Destination>) -> Option<&str> {
    destination.map(|destination| destination.from_address.as_str())
}

/// Notes whether the sender works, so that the Console can say so before there is an alert to send. A
/// broken one is asked about each minute, to notice soon that it works again.
async fn check_sender(state: &mut State, now: i64) -> laravel::Result<()> {
    if state.destination.is_none() {
        state.sender_is_broken = false;
        return Ok(());
    }
    if !state.is_due("sender", CHECK_SENDER_SECONDS, now) && !state.sender_is_broken {
        return Ok(());
    }
    match sender_state().await? {
        SenderState::Ready => state.sender_is_broken = false,
        // Neither says that it's broken, so it stays as it was.
        SenderState::SettingUp | SenderState::Unknown { .. } => {}
        SenderState::NoAwsKey | SenderState::NotSetUp | SenderState::SetupFailed | SenderState::Unverified(_) => {
            state.sender_is_broken = true;
        }
    }

    Ok(())
}

/// What the left menu says about alerts on every page, from what the last checks found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub is_on: bool,
    /// Whether alerts are on but can't reach anyone.
    pub is_failing: bool,
    pub open: usize,
}

pub async fn status() -> laravel::Result<Status> {
    let state = state().await;
    let settings = AlertSettings::current().await?;
    // Until the next check, the last one is about the sender before the one that was just saved.
    let is_about_this_sender = settings
        .as_ref()
        .is_some_and(|settings| from(state.destination.as_ref()) == Some(settings.from_address.as_str()));
    Ok(Status {
        is_on: settings.is_some(),
        is_failing: is_about_this_sender && (state.sender_is_broken || state.send_error.is_some()),
        open: state.open().count(),
    })
}

async fn destination() -> laravel::Result<Option<Destination>> {
    let Some(settings) = AlertSettings::current().await? else {
        return Ok(None);
    };
    Ok(Some(Destination {
        sender: Sender::current().await?,
        email: settings.email,
        from_address: from_address().await?.unwrap_or(settings.from_address),
        outside_check_url: settings.outside_check_url,
    }))
}

/// Emails the news, if any. It stays news until an email about it has been accepted.
async fn deliver(state: &mut State, now: i64) {
    let Some(destination) = state.destination.clone() else {
        // Nobody to tell. Open alerts are sent once there is.
        state.closed.clear();
        state.send_error = None;
        return;
    };
    let updates = state.news(now);
    if updates.is_empty() {
        state.send_error = None;
        return;
    }
    if state
        .send_failed_at
        .is_some_and(|failed| now - failed < RETRY_SENDING_SECONDS)
    {
        return;
    }

    let (subject, text) = compose(&updates, &laravel::config().app.url);
    match send(
        destination.sender.as_ref(),
        &destination.from_address,
        &destination.email,
        &subject,
        &text,
    )
    .await
    {
        Ok(()) => state.told(now),
        Err(refusal) => {
            tracing::error!(%refusal, "an alert couldn't be emailed");
            state.send_error = Some(refusal.message);
            state.send_failed_at = Some(now);
        }
    }
}

/// Sends one email with the key of the Console's Email Service.
pub async fn send(sender: Option<&Sender>, from: &str, to: &str, subject: &str, text: &str) -> Result<(), Refusal> {
    let refused = |message: &str| Refusal {
        code: None,
        message: message.to_owned(),
    };
    let sender = sender.ok_or_else(|| refused("The Console's Email Service isn't set up yet."))?;
    let secret = crypt::decrypt_string(&sender.encrypted_secret)
        .map_err(|_| refused("The Email Service's key can't be read. Run the email setup again."))?;
    let aws = Aws::with_key(sender.key_id.clone(), secret);
    SiteEmail::new(aws)
        .send_text(&format!("CWH3 Cloud <{from}>"), to, subject, text)
        .await
}

/// The email's subject and text. One email carries everything there is to say.
fn compose(updates: &[Update], app_url: &str) -> (String, String) {
    let host = app_url.split("://").nth(1).unwrap_or(app_url).trim_end_matches('/');
    let label = |update: &Update| match update {
        Update::Started(alert) => format!("Alert: {}", alert.title),
        Update::Still(alert) => format!("Still a problem: {}", alert.title),
        Update::Over(alert) => format!("Over: {}", alert.title),
    };
    let subject = match updates {
        [only] => format!("[{host}] {}", label(only)),
        [first, rest @ ..] => format!("[{host}] {} and {} more", label(first), rest.len()),
        [] => String::new(),
    };
    let time = |at: i64| {
        Timestamp::from_second(at)
            .map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_default()
    };

    let mut text = String::new();
    for update in updates {
        let (Update::Started(alert) | Update::Still(alert) | Update::Over(alert)) = update;
        text.push_str(&label(update));
        text.push('\n');
        if matches!(update, Update::Over(_)) {
            text.push_str(&format!("It began at {}.\n", time(alert.since)));
        } else {
            text.push_str(&format!("{}\nSince {}.\n", alert.detail, time(alert.since)));
        }
        text.push_str(&format!("{}{}\n\n", app_url.trim_end_matches('/'), alert.path));
    }
    text.push_str("You get one email when a problem starts, one a day while it lasts, and one when it's over.\n");
    text.push_str(&format!(
        "Change where these go: {}/alerts/settings\n",
        app_url.trim_end_matches('/')
    ));

    (subject, text)
}

/// Tells the outside service that the server is up. It isn't told while alerts can't be emailed, so
/// that it speaks up then too.
async fn tell_outside_check(state: &State) {
    let Some(url) = state
        .destination
        .as_ref()
        .and_then(|destination| destination.outside_check_url.as_deref())
    else {
        return;
    };
    if state.send_error.is_some() || state.sender_is_broken {
        return;
    }
    if let Err(error) = client::get(url).timeout(10.seconds()).await {
        // The address is as good as a password, so only the kind of failure is logged.
        tracing::warn!(
            timed_out = error.to_string().contains("timed out"),
            "the outside check couldn't be reached"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(title: &str) -> Tracked {
        Tracked {
            title: title.to_owned(),
            detail: "Detail.".to_owned(),
            path: "/server/cpu".to_owned(),
            since: 1_797_181_200,
            ..Tracked::default()
        }
    }

    #[test]
    fn one_email_carries_every_update() {
        let (subject, text) = compose(
            &[
                Update::Started(alert("CPU is constantly high")),
                Update::Over(alert("Disk is filling up")),
            ],
            "https://console.example.com",
        );

        assert_eq!(
            subject,
            "[console.example.com] Alert: CPU is constantly high and 1 more"
        );
        assert!(text.contains("Alert: CPU is constantly high\nDetail.\nSince 2026-12-13 17:00 UTC.\nhttps://console.example.com/server/cpu\n"));
        assert!(text.contains("Over: Disk is filling up\nIt began at 2026-12-13 17:00 UTC."));
    }
}
