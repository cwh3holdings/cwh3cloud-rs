use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process;

use crate::support::caddy;
use crate::support::shared_server;

const RESTART_SCRIPT: &str = "/opt/cwh3/bin/cwh3-caddy-restart";

/// Caddy's state, version and memory, and every Domain it serves with its certificate.
pub async fn show() -> laravel::Result<Page> {
    let service = shared_server::unit_status("caddy.service").await;
    let running = service.as_ref().is_some_and(|service| service.state == "active");
    let caddyfile = tokio::fs::read_to_string("/etc/caddy/Caddyfile")
        .await
        .unwrap_or_default();

    let rows = caddy::domains(running).await?;

    Ok(inertia::render(
        "server/Caddy",
        props! {
            service,
            version => caddy::version().await,
            acme_email => caddy::acme_email(&caddyfile),
            domains => rows,
        },
    ))
}

/// Restarts Caddy through its whitelisted root script, so it tries again at once for every
/// certificate it is missing.
pub async fn restart(session: Session) -> laravel::Result<Redirect> {
    let restarted = process::run(["sudo", "-n", RESTART_SCRIPT])
        .await
        .is_ok_and(|result| result.successful());

    let status = if restarted {
        "Caddy restarted and is asking Let's Encrypt again for any certificate it's missing. This page shows the result within a minute or two."
    } else {
        "Caddy couldn't be restarted. Check `journalctl -u caddy` on the server."
    };
    session.flash("status", status.to_owned());

    Ok(redirect!(show))
}
