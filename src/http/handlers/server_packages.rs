use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process;
use serde::Deserialize;

use crate::support::server_packages::{self, OptionalPackage};
use crate::support::server_updates::{self, UBUNTU_UNIT, UNIT as SERVER_UPDATE_UNIT};

/// What `cwh3-server-packages` exits with when it can't start because a package change or an
/// update is already running.
const ALREADY_RUNNING: i32 = 75;
const SCRIPT: &str = "/opt/cwh3/bin/cwh3-server-packages";

#[derive(Deserialize)]
pub struct PackageParams {
    pub package: String,
}

/// The optional Server Packages, which are installed, and the last one added or removed with
/// the end of its output.
pub async fn show() -> laravel::Result<Page> {
    let (last_change, output) = server_packages::read_change().await;
    let updating =
        server_updates::is_running(SERVER_UPDATE_UNIT).await || server_updates::is_running(UBUNTU_UNIT).await;

    Ok(inertia::render(
        "server/Packages",
        props! {
            packages => server_packages::rows().await,
            last_change,
            output,
            updating,
        },
    ))
}

/// Starts adding a package in the background through its whitelisted root script (docs/adr/0006).
pub async fn store(Params(params): Params<PackageParams>, session: Session) -> laravel::Result<Redirect> {
    let package = server_packages::find(&params.package).ok_or_else(|| laravel::abort(404))?;
    let status = run(package, "add").await.unwrap_or_else(|| {
        format!(
            "{} is being added. Sites can use it once this page says it's installed.",
            package.name
        )
    });
    session.flash("status", status);

    Ok(redirect!(show))
}

/// Starts removing a package in the background through its whitelisted root script.
pub async fn destroy(Params(params): Params<PackageParams>, session: Session) -> laravel::Result<Redirect> {
    let package = server_packages::find(&params.package).ok_or_else(|| laravel::abort(404))?;
    let status = run(package, "remove")
        .await
        .unwrap_or_else(|| format!("{} is being removed.", package.name));
    session.flash("status", status);

    Ok(redirect!(show))
}

/// Starts the script, and says why when it didn't start.
async fn run(package: &OptionalPackage, action: &str) -> Option<String> {
    let verb = if action == "add" { "added" } else { "removed" };
    match process::run(["sudo", "-n", SCRIPT, action, package.key]).await {
        Ok(result) if result.successful() => None,
        Ok(result) if result.exit_code() == Some(ALREADY_RUNNING) => Some(result.error_output().trim().to_owned()),
        Ok(result) => {
            tracing::warn!(output = %result.error_output(), "cwh3-server-packages didn't start");
            Some(format!("{} couldn't be {verb}. Check the Console's log.", package.name))
        }
        Err(error) => {
            tracing::warn!(%error, "cwh3-server-packages didn't run");
            Some(format!("{} couldn't be {verb}. Check the Console's log.", package.name))
        }
    }
}
