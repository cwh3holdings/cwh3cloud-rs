use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process;

use crate::models::running_console_release;
use crate::support::server_updates::{self, OUTPUT_PATH, SETUP_PATH, STATUS_PATH, UNIT};
use crate::support::shared_server;

/// What `cwh3-server-update` exits with when an update is already running.
const ALREADY_RUNNING: i32 = 75;

/// Whether the server's setup matches this Console Build, the Ubuntu updates waiting, and the
/// last server update with the end of its output.
pub async fn show() -> laravel::Result<Page> {
    let recorded = tokio::fs::read_to_string(SETUP_PATH).await.ok();
    let own_bootstrap = tokio::fs::read_to_string("server/bootstrap.sh").await.ok();
    let unit_active = shared_server::unit_status(UNIT)
        .await
        .is_some_and(|status| status.state == "active" || status.state == "activating");
    let last_run = tokio::fs::read_to_string(STATUS_PATH)
        .await
        .ok()
        .and_then(|status| server_updates::last_run(&status, unit_active));
    let output = match last_run {
        Some(_) => tokio::fs::read_to_string(OUTPUT_PATH)
            .await
            .ok()
            .map(|output| server_updates::output_tail(&output)),
        None => None,
    };
    let release = running_console_release();

    Ok(inertia::render(
        "server/Updates",
        props! {
            setup => server_updates::setup(recorded.as_deref(), own_bootstrap.as_deref()),
            last_run,
            output,
            packages => server_updates::upgradable().await,
            lists_refreshed => server_updates::lists_refreshed().await,
            reboot_required => server_updates::reboot_required().await,
            can_update => release.as_deref().is_some_and(|release| release.starts_with("build-")),
            release,
        },
    ))
}

/// Starts a server update in the background through its whitelisted root script (docs/adr/0006).
pub async fn store(session: Session) -> laravel::Result<Redirect> {
    let status = match process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-server-update"]).await {
        Ok(result) if result.successful() => {
            "The server update has started. It installs the Ubuntu updates and reapplies the server's setup, and restarts the Console near the end."
        }
        Ok(result) if result.exit_code() == Some(ALREADY_RUNNING) => "A server update is already running.",
        Ok(result) => {
            tracing::warn!(output = %result.error_output(), "cwh3-server-update didn't start");
            "The server update couldn't be started. Run `sudo cwh3-update` on the server instead."
        }
        Err(error) => {
            tracing::warn!(%error, "cwh3-server-update didn't run");
            "The server update couldn't be started. Run `sudo cwh3-update` on the server instead."
        }
    };
    session.flash("status", status.to_owned());

    Ok(redirect!(show))
}
