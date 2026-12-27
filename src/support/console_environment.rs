//! Checks on a new .env for the Console itself, run before the Environment page saves it. A
//! mistake there would take the page down too, so the Console refuses settings it can tell it
//! couldn't start with. Anything it can't tell is caught after saving: `cwh3-console-env-restart`
//! puts the replaced .env back when the Console doesn't come back with the new one.

use std::str::FromStr;
use std::time::Duration;

use laravel::config::database::ConnectionConfig;
use laravel::crypt::{Cipher, Encrypter};

use crate::models::Site;
use crate::support::{console_name, site_environment};

/// Written by `cwh3-console-env-restart` when it put the Console's previous .env back. Holds the
/// name of the version that failed.
pub const REVERTED_FILE: &str = "/var/lib/cwh3/console-env-reverted";

/// How long the database check waits before giving up.
const DATABASE_TIMEOUT: Duration = Duration::from_secs(5);

/// Why the Console couldn't start with `new`, which replaces `current`. Empty when the checks pass.
pub async fn problems(current: &str, new: &str) -> Vec<String> {
    let (Ok(current), Ok(new)) = (site_environment::parse(current), site_environment::parse(new)) else {
        return Vec::new();
    };
    let value = |settings: &[(String, String)], key: &str| {
        settings
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
            .filter(|value| !value.is_empty())
    };
    let mut problems = Vec::new();

    match value(&new, "APP_KEY") {
        None => problems.push("APP_KEY is missing. The Console encrypts its sessions and data with it.".to_owned()),
        Some(key) => match value(&new, "APP_CIPHER").map_or(Ok(Cipher::default()), |name| Cipher::from_str(&name)) {
            Err(_) => problems.push("APP_CIPHER isn't a cipher the Console knows.".to_owned()),
            Ok(cipher) => {
                if Encrypter::new(&key, cipher).is_err() {
                    problems.push(format!("APP_KEY isn't a valid {cipher} key."));
                }
            }
        },
    }

    match value(&new, "APP_URL") {
        None => problems.push("APP_URL is missing.".to_owned()),
        Some(url) if !is_web_address(&url) => {
            problems.push("APP_URL has to be a web address, such as https://console.example.com.".to_owned());
        }
        Some(url) => {
            // Its sign-in, webhook and links all follow the main Domain, which the Domains page moves
            // along with this.
            let before = value(&current, "APP_URL").map(|url| host(&url));
            if before.is_some_and(|before| before != host(&url))
                && main_domain().await.is_some_and(|main| main != host(&url))
            {
                problems.push("Change the Console's address on its Domains page instead of in APP_URL.".to_owned());
            }
        }
    }

    // The Console finds what it made in AWS by this, so only the page that moves the labels along
    // changes it.
    if value(&new, console_name::KEY) != value(&current, console_name::KEY) {
        problems.push(match value(&current, console_name::KEY) {
            Some(name) => format!(
                "{} has to stay {name}. Change it on the Console name page.",
                console_name::KEY
            ),
            None => format!("Set {} on the Console name page instead.", console_name::KEY),
        });
    }

    for key in ["SERVER_HOST", "SERVER_PORT"] {
        let before = value(&current, key);
        if before.is_some() && value(&new, key) != before {
            problems.push(format!(
                "{key} has to stay {}, because the Shared Server sends the Console's domain there.",
                before.unwrap_or_default()
            ));
        }
    }

    if value(&new, "DB_CONNECTION").is_some_and(|connection| connection != "postgres") {
        problems.push("DB_CONNECTION has to be postgres.".to_owned());
    }
    match value(&new, "DATABASE_URL") {
        None => problems.push("DATABASE_URL is missing.".to_owned()),
        Some(url) => {
            if let Err(reason) = connects(url).await {
                // The URL may hold a password, so neither it nor the driver's error is shown.
                tracing::warn!(%reason, "the Console's new DATABASE_URL didn't connect");
                problems.push("The Console couldn't connect to its database with the new DATABASE_URL.".to_owned());
            }
        }
    }

    problems
}

/// The version that failed the last time the Console's .env was put back, if that happened since
/// the last save.
pub fn reverted() -> Option<String> {
    std::fs::read_to_string(REVERTED_FILE)
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// The Console's main Domain, as its Domains page has it.
async fn main_domain() -> Option<String> {
    let site = Site::first_where(Site::name.eq(Site::CONSOLE)).await.ok().flatten()?;
    Some(site.domain).filter(|domain| !domain.is_empty())
}

/// The host in a web address, without its port.
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.split_once(':').map_or(host, |(name, _)| name).to_ascii_lowercase()
}

fn is_web_address(url: &str) -> bool {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| !host.is_empty() && !host.contains(char::is_whitespace))
}

async fn connects(url: String) -> Result<(), String> {
    let manager = laravel::db::manager();
    let mut config = ConnectionConfig::new(url);
    config.max_connections = 1;
    let connection = manager.connect(config).map_err(|error| error.to_string())?;
    let result = tokio::time::timeout(DATABASE_TIMEOUT, connection.server_version()).await;
    connection.close().await;

    match result {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("timed out".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::is_web_address;

    #[test]
    fn knows_a_web_address() {
        assert!(is_web_address("https://console.example.com"));
        assert!(is_web_address("http://127.0.0.1:8001/"));
        assert!(!is_web_address("console.example.com"));
        assert!(!is_web_address("https://"));
    }
}
