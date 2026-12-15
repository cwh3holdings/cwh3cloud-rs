//! Sets up the Console's GitHub App in one go. The Console sends GitHub a manifest that
//! describes the App, the person creates it on GitHub with one click, and GitHub sends them back
//! with a one-time code. The Console swaps that code for the App's client ID, private key and
//! webhook secret, and saves them to its own .env, the same way its Environment page does.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use laravel::prelude::*;
use laravel::process::{self, Process};
use serde_json::{Value, json};

use crate::config::services::GitHub;
use crate::support::site_environment::{self, CHANGED_SINCE_READ, SCRIPT};
use crate::support::{console_environment, github};

/// Where the page keeps the state it sent GitHub, to check the code that comes back is for it.
pub const STATE_KEY: &str = "github_manifest_state";

/// GitHub's longest App name.
const MAX_NAME: usize = 34;

/// The App GitHub registered, once it's saved.
pub struct Connected {
    pub slug: String,
}

/// The manifest GitHub creates the App from. The App can only read code and is never public.
pub fn manifest() -> Value {
    let url = laravel::config().app.url.trim_end_matches('/').to_owned();
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(&url)
        .split('/')
        .next()
        .unwrap_or_default();
    let mut name = format!("CWH3 Cloud {host}");
    if name.len() > MAX_NAME {
        name = name
            .chars()
            .take(MAX_NAME)
            .collect::<String>()
            .trim_end_matches(['.', '-'])
            .to_owned();
    }

    json!({
        "name": name,
        "url": url,
        "description": "Deploys this CWH3 Cloud Console's Sites from their GitHub repositories.",
        "hook_attributes": { "url": format!("{url}/github/webhook"), "active": true },
        "redirect_url": format!("{url}/server/github/callback"),
        "setup_url": format!("{url}/server/github"),
        "public": false,
        "default_permissions": { "contents": "read", "metadata": "read" },
        "default_events": ["push"],
    })
}

/// Swaps GitHub's one-time `code` for the new App and saves it to the Console's .env, which
/// restarts the Console a few seconds later. The error is a sentence for the person.
pub async fn connect(code: &str) -> Result<Connected, String> {
    let (private_key_path, current_secret) = {
        let config = laravel::config();
        let settings = config.section::<GitHub>();
        (settings.private_key_path.clone(), settings.webhook_secret.clone())
    };
    let key_folder = private_key_path
        .as_deref()
        .and_then(|path| Path::new(path).parent())
        .filter(|folder| !folder.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .ok_or("GITHUB_APP_PRIVATE_KEY_PATH isn't set in the Console's .env, so it has nowhere to keep the App's key. Run the server's bootstrap again to set it.")?;

    let app = github::register_from_manifest(code).await.map_err(|error| {
        tracing::warn!(%error, "GitHub didn't register the App from the manifest");
        "GitHub didn't hand over the new App. Its code works once, within an hour, so start again from this page."
            .to_owned()
    })?;
    if !is_client_id(&app.client_id) || !is_slug(&app.slug) || !github::is_usable_key(&app.pem) {
        return Err("GitHub's answer didn't look like a GitHub App, so nothing was saved.".to_owned());
    }

    let webhook_secret = match app.webhook_secret.as_deref().filter(|secret| is_secret(secret)) {
        Some(secret) => secret.to_owned(),
        None => {
            let secret = current_secret
                .filter(|secret| is_secret(secret))
                .unwrap_or_else(|| laravel::str::random(40));
            github::set_webhook_secret(&app.client_id, &app.pem, &secret).await.map_err(|error| {
                tracing::warn!(%error, "couldn't set the new App's webhook secret");
                format!(
                    "GitHub created the App {}, but the Console couldn't give it a webhook secret. Delete that App on GitHub and start again.",
                    app.slug
                )
            })?;
            secret
        }
    };

    let current = read().await?;
    let key_path = key_folder.join(format!("github-app-{}.pem", app.id));
    let key_path_text = key_path
        .to_str()
        .filter(|path| !path.contains(char::is_whitespace))
        .ok_or("The folder for the App's key has a space in its path, so it can't go in the .env as it is.")?;
    let mut updated = site_environment::set_value(&current, "GITHUB_APP_CLIENT_ID", &app.client_id);
    updated = site_environment::set_value(&updated, "GITHUB_APP_PRIVATE_KEY_PATH", key_path_text);
    updated = site_environment::set_value(&updated, "GITHUB_WEBHOOK_SECRET", &webhook_secret);

    let problems = console_environment::problems(&current, &updated).await;
    if !problems.is_empty() {
        return Err(format!(
            "The Console's .env has a problem that stops it from being saved: {} Fix it on the Console's Environment page, then start again.",
            problems.join(" ")
        ));
    }

    write_key(&key_path, &app.pem).map_err(|error| {
        tracing::error!(%error, "couldn't write the GitHub App's key");
        "The Console couldn't write the App's key next to its .env, so nothing was saved.".to_owned()
    })?;
    if let Err(problem) = save(&current, updated).await {
        let _ = std::fs::remove_file(&key_path);
        return Err(problem);
    }

    Ok(Connected { slug: app.slug })
}

/// The Console's own .env as it is now.
async fn read() -> Result<String, String> {
    let unreadable = "The Console couldn't read its own .env, so nothing was saved.";
    let result = process::run(["sudo", "-n", SCRIPT, "console", "show"])
        .await
        .map_err(|_| unreadable)?;
    if result.failed() {
        return Err(unreadable.to_owned());
    }

    Ok(result.output().into_owned())
}

/// Saves the Console's new .env, which keeps the one it replaces and restarts the Console.
async fn save(current: &str, updated: String) -> Result<(), String> {
    let result = Process::new([
        "sudo",
        "-n",
        SCRIPT,
        "console",
        "save",
        &site_environment::sha256(current),
    ])
    .input(updated)
    .timeout(2.minutes())
    .run()
    .await
    .map_err(|_| "The Shared Server couldn't save the Console's .env.".to_owned())?;
    if result.exit_code() == Some(CHANGED_SINCE_READ) {
        return Err("The Console's .env changed while this was saving, so it wasn't saved. Start again.".to_owned());
    }
    if result.failed() {
        let reason = result
            .error_output()
            .trim()
            .lines()
            .last()
            .unwrap_or_default()
            .to_owned();
        tracing::error!(%reason, "cwh3-site-env couldn't save the Console's .env");
        return Err(format!("The Shared Server couldn't save the Console's .env. {reason}"));
    }

    Ok(())
}

/// Writes the key readable only by the Console, replacing a file of the same name all at once.
fn write_key(path: &Path, pem: &str) -> std::io::Result<()> {
    let temporary = PathBuf::from(format!("{}.new", path.display()));
    let _ = std::fs::remove_file(&temporary);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(pem.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)
}

fn is_client_id(value: &str) -> bool {
    (8..=40).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
}

fn is_slug(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A secret the .env can hold as it is.
fn is_secret(value: &str) -> bool {
    (16..=128).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The one-time code GitHub sends back.
pub fn is_code(value: &str) -> bool {
    (1..=128).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

/// GitHub's rule for account and organization names: letters, digits and single hyphens, not at
/// either end, at most 39 characters.
pub fn is_account_name(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=39).contains(&bytes.len())
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        && bytes.first() != Some(&b'-')
        && bytes.last() != Some(&b'-')
        && !value.contains("--")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_follow_githubs_rule() {
        assert!(is_account_name("example-org"));
        assert!(is_account_name("a1"));
        assert!(!is_account_name("-example"));
        assert!(!is_account_name("example-"));
        assert!(!is_account_name("ex--ample"));
        assert!(!is_account_name("ex/ample"));
        assert!(!is_account_name(&"a".repeat(40)));
    }

    #[test]
    fn checks_what_github_sends_back() {
        assert!(is_client_id("Iv23liAbCdEf123"));
        assert!(!is_client_id("Iv1 with space"));
        assert!(is_slug("cwh3-cloud-console-example-com"));
        assert!(!is_slug("Bad/Slug"));
        assert!(is_code("a1b2c3d4"));
        assert!(!is_code("a1b2&x=1"));
        assert!(!is_secret("short"));
    }
}
