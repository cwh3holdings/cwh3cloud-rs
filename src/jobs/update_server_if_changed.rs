use laravel::process;
use laravel::queue::{Queueable, job};

use crate::support::server_updates::{self, SETUP_PATH, UBUNTU_UNIT, UNIT};

/// Brings the Shared Server's setup up to date after the Console deploys a Build of itself whose
/// bootstrap.sh differs from the one the server last applied, so changes to the server's services
/// and settings arrive with the Console's code. It runs a little after the Deployment, in the new
/// Build, and starts `cwh3-server-update`, the same update the Updates page offers. It does
/// nothing while a server update or an install of Ubuntu's updates is running, or when the server
/// hasn't recorded its setup.
#[derive(Queueable)]
pub struct UpdateServerIfChanged;

#[job(timeout = 2.minutes())]
impl UpdateServerIfChanged {
    async fn handle(self) -> laravel::Result<()> {
        let recorded = tokio::fs::read_to_string(SETUP_PATH).await.ok();
        let own_bootstrap = tokio::fs::read_to_string("server/bootstrap.sh").await.ok();
        if !needs_update(recorded.as_deref(), own_bootstrap.as_deref()) {
            return Ok(());
        }
        if server_updates::is_running(UNIT).await || server_updates::is_running(UBUNTU_UNIT).await {
            tracing::info!("the server's setup differs from the Console's, but an update is running");
            return Ok(());
        }

        match process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-server-update"]).await {
            Ok(result) if result.successful() => {
                tracing::info!("started a server update: the server's setup differed from the Console's");
            }
            Ok(result) => {
                tracing::warn!(output = %result.error_output(), "cwh3-server-update didn't start");
            }
            Err(error) => tracing::warn!(%error, "cwh3-server-update didn't run"),
        }
        Ok(())
    }
}

/// Whether the server recorded a setup from another bootstrap.sh than this Build's.
fn needs_update(recorded: Option<&str>, own_bootstrap: Option<&str>) -> bool {
    server_updates::setup(recorded, own_bootstrap).matches_console == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::site_environment::sha256;

    #[test]
    fn only_a_setup_from_another_bootstrap_needs_an_update() {
        let recorded = format!("bootstrap_sha256={}\napplied=1797200000\n", sha256("script"));

        assert!(needs_update(Some(&recorded), Some("newer script")));
        assert!(!needs_update(Some(&recorded), Some("script")));
        assert!(!needs_update(None, Some("script")));
        assert!(!needs_update(Some(&recorded), None));
    }
}
