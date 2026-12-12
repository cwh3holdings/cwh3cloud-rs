use laravel::prelude::*;
use laravel::process;

use crate::http::handlers::dashboard;

/// Restarts the Shared Server in one minute through its whitelisted root script (docs/adr/0006).
pub async fn store(session: Session) -> laravel::Result<Redirect> {
    let restarted = process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-server-restart"])
        .await
        .is_ok_and(|result| result.successful());

    let status = if restarted {
        "The Shared Server restarts in one minute. The Console will be back a minute or two after that."
    } else {
        "The Shared Server couldn't be restarted. Check `journalctl -u cwh3-console` on the server."
    };
    session.flash("status", status.to_owned());

    Ok(redirect!(dashboard::show))
}
