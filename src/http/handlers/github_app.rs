use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::models::Site;
use crate::support::github;
use crate::support::github_app_setup::{self, STATE_KEY};

#[derive(Serialize)]
struct Connected {
    name: String,
    owner: Option<String>,
    install_url: String,
}

/// An account the App is installed on: each repository it can read, with the Sites that use it.
#[derive(Serialize)]
struct Installation {
    account: String,
    manage_url: String,
    repositories: Vec<Repository>,
}

#[derive(Serialize)]
struct Repository {
    name: String,
    sites: Vec<String>,
}

/// The Console's GitHub App: the one it's connected to, and a button that has GitHub create one
/// from the Console's manifest. Its route asks for the password again, because creating an App
/// rewrites the Console's .env.
pub async fn show(session: Session) -> laravel::Result<Page> {
    let state = match session.get::<String>(STATE_KEY).filter(|state| state.len() == 40) {
        Some(state) => state,
        None => {
            let state = laravel::str::random(40);
            session.put(STATE_KEY, state.clone());
            state
        }
    };

    let is_configured = github::is_configured();
    let (connected, problem) = if is_configured {
        match github::app().await {
            Ok(app) => (
                Some(Connected {
                    install_url: install_url(&app.slug),
                    name: app.name,
                    owner: app.owner.map(|owner| owner.login),
                }),
                None,
            ),
            Err(error) => {
                tracing::warn!(%error, "couldn't read the Console's GitHub App");
                (
                    None,
                    Some(
                        "The Console has GitHub App settings, but GitHub didn't accept them. The App may have been deleted or its key replaced. Create a new App below.",
                    ),
                )
            }
        }
    } else {
        (None, None)
    };

    // Only an App GitHub accepted can list where it's installed.
    let (installations, unreachable) = if connected.is_some() {
        match github::installations().await {
            Ok(found) => {
                let sites = Site::query().order_by(Site::name).get().await?;
                let (installations, unreachable) = with_sites(found, &sites);
                (Some(installations), unreachable)
            }
            Err(error) => {
                tracing::warn!(%error, "couldn't list the GitHub App's repositories");
                (None, Vec::new())
            }
        }
    } else {
        (None, Vec::new())
    };

    Ok(inertia::render(
        "server/GitHub",
        props! {
            state,
            manifest => github_app_setup::manifest().to_string(),
            is_configured,
            connected,
            problem,
            installations,
            unreachable,
        },
    ))
}

/// Pairs each repository with the Sites that deploy from it, and names the Sites whose repository
/// the App can't read. The Console itself is left out: it reads its own public repository without
/// the App.
fn with_sites(found: Vec<github::Installation>, sites: &[Site]) -> (Vec<Installation>, Vec<String>) {
    let users = |repository: &str| -> Vec<String> {
        sites
            .iter()
            .filter(|site| !site.is_console() && site.repository.eq_ignore_ascii_case(repository))
            .map(|site| site.name.clone())
            .collect()
    };
    let unreachable = sites
        .iter()
        .filter(|site| !site.is_console())
        .filter(|site| {
            !found.iter().any(|installation| {
                installation
                    .repositories
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&site.repository))
            })
        })
        .map(|site| site.name.clone())
        .collect();
    let installations = found
        .into_iter()
        .map(|installation| Installation {
            account: installation.account,
            manage_url: installation.manage_url,
            repositories: installation
                .repositories
                .into_iter()
                .map(|name| Repository {
                    sites: users(&name),
                    name,
                })
                .collect(),
        })
        .collect();

    (installations, unreachable)
}

#[derive(Deserialize)]
pub struct AccountParams {
    login: String,
}

/// Whether a GitHub login is an organization, a person, or unknown to GitHub, so the page can
/// catch a mistyped organization before sending the person to GitHub.
pub async fn account(Params(params): Params<AccountParams>) -> laravel::Result<Response> {
    let kind = if github_app_setup::is_account_name(&params.login) {
        github::account_kind(&params.login).await
    } else {
        github::AccountKind::Missing
    };

    Ok(serde_json::to_string(&serde_json::json!({ "kind": kind }))?.with_header("content-type", "application/json"))
}

#[laravel::query]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
}

/// Where GitHub sends the person back after creating the App. Saves the App's settings, then
/// sends them on to choose which repositories it can read.
pub async fn callback(session: Session, Query(query): Query<Callback>) -> laravel::Result<Redirect> {
    let expected: Option<String> = session.pull(STATE_KEY);
    let matches = expected.is_some() && expected == query.state;
    let code = query.code.filter(|code| github_app_setup::is_code(code));
    let Some(code) = code.filter(|_| matches) else {
        session.flash(
            "status",
            "That link back from GitHub wasn't for this page, so nothing was saved. Start again from here.".to_owned(),
        );
        return Ok(redirect!(show));
    };

    match github_app_setup::connect(&code).await {
        Ok(connected) => {
            session.flash(
                "status",
                format!(
                    "The GitHub App {} is set up and the Console is restarting with it. Choose the repositories it can read on GitHub.",
                    connected.slug
                ),
            );
            Ok(Redirect::to(install_url(&connected.slug)))
        }
        Err(problem) => {
            session.flash("status", problem);
            Ok(redirect!(show))
        }
    }
}

/// GitHub's page for choosing which repositories the App can read.
fn install_url(slug: &str) -> String {
    format!("https://github.com/apps/{slug}/installations/new")
}
