//! Reads and saves the Console's own `.env` for the pages that write settings into it, the same way
//! its Environment page does. Errors are sentences for the person.

use laravel::prelude::*;
use laravel::process::{self, Process};

use crate::support::site_environment::{self, CHANGED_SINCE_READ, SCRIPT};

/// Sets each setting and saves the `.env`, which restarts the Console a few seconds later. Values
/// are written as they are, so they must not need quoting.
pub async fn set(settings: &[(&str, &str)]) -> Result<(), String> {
    let current = read().await?;
    let updated = settings.iter().fold(current.clone(), |contents, (key, value)| {
        site_environment::set_value(&contents, key, value)
    });
    save(&current, updated).await
}

/// The Console's own .env as it is now.
pub async fn read() -> Result<String, String> {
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
pub async fn save(current: &str, updated: String) -> Result<(), String> {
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
