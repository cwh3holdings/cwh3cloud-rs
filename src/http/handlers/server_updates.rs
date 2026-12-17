use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process;

use crate::models::running_console_release;
use crate::support::server_updates::{
    self, OUTPUT_PATH, SETUP_PATH, STATUS_PATH, UBUNTU_OUTPUT_PATH, UBUNTU_STATUS_PATH, UBUNTU_UNIT, UNIT,
};

/// What `cwh3-server-update` and `cwh3-ubuntu-update` exit with when they can't start because
/// one of them is already running.
const ALREADY_RUNNING: i32 = 75;
const UBUNTU_SCRIPT: &str = "/opt/cwh3/bin/cwh3-ubuntu-update";

/// Whether the server's setup matches this Console Build, the Ubuntu updates waiting, the last
/// server update and the last install of Ubuntu's updates with the end of their output, and what
/// Ubuntu's own automatic updates last did.
pub async fn show() -> laravel::Result<Page> {
    let recorded = tokio::fs::read_to_string(SETUP_PATH).await.ok();
    let own_bootstrap = tokio::fs::read_to_string("server/bootstrap.sh").await.ok();
    let (last_run, output) = server_updates::read_run(STATUS_PATH, OUTPUT_PATH, UNIT).await;
    let (ubuntu_run, ubuntu_output) =
        server_updates::read_run(UBUNTU_STATUS_PATH, UBUNTU_OUTPUT_PATH, UBUNTU_UNIT).await;
    let release = running_console_release();

    Ok(inertia::render(
        "server/Updates",
        props! {
            setup => server_updates::setup(recorded.as_deref(), own_bootstrap.as_deref()),
            last_run,
            output,
            ubuntu_run,
            ubuntu_output,
            automatic_log => automatic_log().await,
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
            "The server update has started. It reapplies the server's setup and restarts the Console near the end."
                .to_owned()
        }
        Ok(result) if result.exit_code() == Some(ALREADY_RUNNING) => {
            busy_reason(&result.error_output(), "A server update is already running.")
        }
        Ok(result) => {
            tracing::warn!(output = %result.error_output(), "cwh3-server-update didn't start");
            "The server update couldn't be started. Run `sudo cwh3-update` on the server instead.".to_owned()
        }
        Err(error) => {
            tracing::warn!(%error, "cwh3-server-update didn't run");
            "The server update couldn't be started. Run `sudo cwh3-update` on the server instead.".to_owned()
        }
    };
    session.flash("status", status);

    Ok(redirect!(show))
}

/// Starts installing every pending Ubuntu update in the background through its whitelisted root
/// script (docs/adr/0006).
pub async fn install_ubuntu(session: Session) -> laravel::Result<Redirect> {
    let status = match process::run(["sudo", "-n", UBUNTU_SCRIPT]).await {
        Ok(result) if result.successful() => {
            "Ubuntu's updates have started installing. Sites keep running, and the server isn't restarted.".to_owned()
        }
        Ok(result) if result.exit_code() == Some(ALREADY_RUNNING) => {
            busy_reason(&result.error_output(), "Ubuntu's updates are already installing.")
        }
        Ok(result) => {
            tracing::warn!(output = %result.error_output(), "cwh3-ubuntu-update didn't start");
            "Ubuntu's updates couldn't be started. Run `sudo apt-get upgrade` on the server instead.".to_owned()
        }
        Err(error) => {
            tracing::warn!(%error, "cwh3-ubuntu-update didn't run");
            "Ubuntu's updates couldn't be started. Run `sudo apt-get upgrade` on the server instead.".to_owned()
        }
    };
    session.flash("status", status);

    Ok(redirect!(show))
}

/// The script's own words for why it can't start: another update is running.
fn busy_reason(error_output: &str, fallback: &str) -> String {
    let reason = error_output.trim();
    if reason.is_empty() { fallback } else { reason }.to_owned()
}

/// The end of the log Ubuntu writes when it installs security updates by itself.
async fn automatic_log() -> Option<String> {
    let result = process::run(["sudo", "-n", UBUNTU_SCRIPT, "automatic-log"])
        .await
        .ok()?;
    let output = result.output();
    (result.successful() && !output.trim().is_empty()).then(|| output.into_owned())
}
