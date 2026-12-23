//! Alerts: checks the Shared Server and every Site each minute, and emails the Console's owner
//! when something is wrong, once a day while it stays wrong, and when it's over.
//!
//! The Console's scheduler runs this, not its queue worker, so a stuck queue can't hold it up. What
//! it found is kept in a file (`ALERTS_STATE_PATH`), not in Postgres, and so is where to send alerts,
//! so that it can still say that Postgres is down.

mod checks;
mod state;

use laravel::http::client;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::config::services::Alerts as AlertsConfig;
use crate::models::AlertSettings;
use crate::support::aws::{Aws, Refusal};
use crate::support::site_email::{self, SiteEmail};
use crate::support::{postgres, shared_server};

pub use checks::Limits;
pub use state::{Finding, State, Tracked, Update};

/// After an email couldn't be sent, how long to wait before trying again.
const RETRY_SENDING_SECONDS: i64 = 300;

/// Where alerts go, as the scheduler last read it from the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub email: String,
    pub from_address: String,
    /// The outside service's address that is asked for each minute, so it notices when the
    /// whole server is down.
    pub outside_check_url: Option<String>,
}

/// The address alerts come from: `alerts@` the domain the Console's own Domain sends as.
pub async fn from_address() -> Option<String> {
    let domain = site_email::sending_domain(&shared_server::console_domain()?).await;
    Some(format!("alerts@{domain}"))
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
        state.destination = destination().await?;
    }
    let findings = checks::run(&mut state, has_database, now).await;
    state.apply(findings, now);
    deliver(&mut state, now).await;
    // Saved before the outside check, which can take a while to answer.
    state::save(&path, &state).await?;
    tell_outside_check(&state).await;

    Ok(())
}

async fn destination() -> laravel::Result<Option<Destination>> {
    Ok(AlertSettings::current().await?.map(|settings| Destination {
        email: settings.email,
        from_address: settings.from_address,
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
    match send(&destination.from_address, &destination.email, &subject, &text).await {
        Ok(()) => state.told(now),
        Err(refusal) => {
            tracing::error!(%refusal, "an alert couldn't be emailed");
            state.send_error = Some(refusal.message);
            state.send_failed_at = Some(now);
        }
    }
}

/// Sends one email with the Console's own AWS key.
pub async fn send(from: &str, to: &str, subject: &str, text: &str) -> Result<(), Refusal> {
    let aws = Aws::from_config().ok_or_else(|| Refusal {
        code: None,
        message: "The Console has no AWS key, so it can't send email.".to_owned(),
    })?;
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
        "Change where these go: {}/settings/alerts\n",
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
    if state.send_error.is_some() {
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
