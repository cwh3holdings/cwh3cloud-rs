use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::validation::invalid;
use serde::Serialize;

use crate::models::Site;
use crate::support::{console_environment, site_environment};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-env";

/// `cwh3-site-env` exits with this when the .env changed after the Console read it.
const CHANGED_SINCE_READ: i32 = 75;

#[derive(Serialize)]
struct Setting {
    key: String,
    value: String,
    managed: Option<&'static str>,
}

#[derive(Serialize)]
struct Version {
    name: String,
    replaced_at: Option<String>,
}

#[derive(Serialize)]
struct Restoring {
    version: Version,
    contents: String,
}

#[laravel::query]
pub struct ShowEnvironment {
    restore: Option<String>,
}

/// The Site's .env, or the Console's own. It holds secrets, so its route asks for the password
/// again first.
pub async fn show(site: Site, Query(query): Query<ShowEnvironment>) -> laravel::Result<Page> {
    let current = read(&site, None).await?;
    let settings = current.as_deref().and_then(|contents| {
        site_environment::parse(contents).ok().map(|settings| {
            settings
                .into_iter()
                .map(|(key, value)| Setting {
                    managed: site_environment::managed_reason(&key),
                    key,
                    value,
                })
                .collect::<Vec<_>>()
        })
    });
    let versions = if current.is_some() {
        versions(&site).await?
    } else {
        Vec::new()
    };
    let restoring = match query.restore {
        Some(name) if versions.iter().any(|version| version.name == name) => {
            read(&site, Some(&name)).await?.map(|contents| Restoring {
                version: version(name),
                contents,
            })
        }
        _ => None,
    };

    Ok(inertia::render(
        "sites/Environment",
        props! {
            sha256 => current.as_deref().map(site_environment::sha256),
            is_console => site.is_console(),
            reverted => site.is_console().then(console_environment::reverted).flatten(),
            site,
            contents => current,
            settings,
            versions,
            restoring,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateEnvironment {
    contents: Option<String>,
    #[validate(required, regex(r"\A[0-9a-f]{64}\z"))]
    sha256: String,
    /// Set by "Save anyway", after the page has listed the Console's own settings that the change touches.
    #[serde(default)]
    save_anyway: bool,
}

/// Saves a change to the .env, keeping the one it replaces, and restarts the Site. The Console
/// checks a new .env of its own first, and restarts a few seconds after saving it.
pub async fn update(site: Site, session: Session, Valid(form): Valid<UpdateEnvironment>) -> laravel::Result<Redirect> {
    let contents = site_environment::normalize(&form.contents.unwrap_or_default());
    if let Some(problem) = site_environment::problem_with(&contents) {
        invalid!(contents => problem);
    }

    let current = read(&site, None).await?.unwrap_or_default();
    if site_environment::sha256(&current) != form.sha256 {
        invalid!(contents => "The .env changed on the server since you opened it, so this wasn't saved. Copy your change, cancel, and edit again.");
    }

    if site.is_console() {
        let problems = console_environment::problems(&current, &contents).await;
        if !problems.is_empty() {
            invalid!(contents => format!("The Console couldn't start with this, so it wasn't saved. {}", problems.join(" ")));
        }
    }

    let changed = site_environment::changed_managed_keys(&current, &contents);
    if !changed.is_empty() && !form.save_anyway {
        invalid!(managed => changed.join(","));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "save", &form.sha256])
        .input(contents)
        .timeout(2.minutes())
        .run()
        .await?;
    let last_line = |text: &str| text.trim().lines().last().unwrap_or_default().to_owned();
    if result.exit_code() == Some(CHANGED_SINCE_READ) {
        invalid!(contents => "The .env changed on the server since you opened it, so this wasn't saved. Copy your change, cancel, and edit again.");
    }
    if result.failed() {
        tracing::error!(site = %site.name, reason = %last_line(&result.error_output()), "cwh3-site-env save failed");
        invalid!(contents => format!("The Shared Server couldn't save the .env. {}", last_line(&result.error_output())));
    }

    let mut status = last_line(&result.output());
    let warning = last_line(&result.error_output());
    if !warning.is_empty() {
        status = format!("{status} {warning}");
    }
    session.flash("status", status);

    Ok(redirect!(show, &site))
}

/// The Site's .env, or an earlier version of it. `None` when the server doesn't hand it over.
async fn read(site: &Site, version: Option<&str>) -> laravel::Result<Option<String>> {
    let mut command = vec!["sudo", "-n", SCRIPT, &site.name, "show"];
    command.extend(version);
    let result = process::run(command).await?;

    Ok(result.successful().then(|| result.output().into_owned()))
}

/// The earlier versions kept on the server, newest first.
async fn versions(site: &Site) -> laravel::Result<Vec<Version>> {
    let result = process::run(["sudo", "-n", SCRIPT, &site.name, "versions"]).await?;
    if result.failed() {
        return Ok(Vec::new());
    }

    Ok(result
        .output()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| version(line.to_owned()))
        .collect())
}

fn version(name: String) -> Version {
    Version {
        replaced_at: replaced_at(&name),
        name,
    }
}

/// A version is named after when it was replaced, in UTC: `20261212T221100Z`, maybe with `-2` after.
fn replaced_at(name: &str) -> Option<String> {
    let stamp = name.split('-').next()?;
    let digits =
        |range: std::ops::Range<usize>| stamp.get(range).filter(|part| part.bytes().all(|b| b.is_ascii_digit()));
    if stamp.len() != 16 || stamp.as_bytes()[8] != b'T' || !stamp.ends_with('Z') {
        return None;
    }

    Some(format!(
        "{}-{}-{}T{}:{}:{}Z",
        digits(0..4)?,
        digits(4..6)?,
        digits(6..8)?,
        digits(9..11)?,
        digits(11..13)?,
        digits(13..15)?
    ))
}

#[cfg(test)]
mod tests {
    use super::replaced_at;

    #[test]
    fn reads_when_a_version_was_replaced() {
        assert_eq!(replaced_at("20261212T221100Z").as_deref(), Some("2026-12-12T22:11:00Z"));
        assert_eq!(
            replaced_at("20261212T221100Z-2").as_deref(),
            Some("2026-12-12T22:11:00Z")
        );
        assert_eq!(replaced_at("nonsense"), None);
    }
}
