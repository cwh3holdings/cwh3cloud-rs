//! The rows of the Site page's Services card: what the Site runs on, with live state, then its
//! optional Services, in the order and words the PHP Console's card uses. PHP's "PHP (its own
//! PHP-FPM pool)" row is the Site's own service here: its app's, or its own PHP-FPM.

use serde::Serialize;

use crate::models::{SetupStatus, Site};
use crate::support::postgres::Database;
use crate::support::site_services::{ServiceState, Services};
use crate::support::{background, shared_server};

/// Where Caddy keeps each Site's entry (`server/lib/cwh3-site.sh`).
const CADDY_SITES_DIR: &str = "/etc/caddy/sites";

/// One row of the Services card.
#[derive(Debug, PartialEq, Serialize)]
pub struct ServiceRow {
    pub label: &'static str,
    /// A badge color: green, red, blue, amber or zinc.
    pub color: &'static str,
    pub state: String,
    pub detail: String,
    /// The Service's own page, once the Site can use it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

/// What the rows are read from.
pub struct Facts<'a> {
    pub caddy_has_entry: bool,
    pub caddy_running: bool,
    pub postgres_running: bool,
    pub services: Option<Services>,
    pub database: Option<&'a Database>,
    /// Whether the queue worker, the scheduler and Realtime are on, or `None` when the server couldn't say.
    pub queue_on: Option<bool>,
    pub scheduler_on: Option<bool>,
    pub realtime_on: Option<bool>,
}

/// The Services card's rows for the Site, read from the Shared Server.
pub async fn of(
    site: &Site,
    services: Option<Services>,
    database: Option<&Database>,
) -> laravel::Result<Vec<ServiceRow>> {
    let queue_on = if site.is_console() {
        None
    } else {
        background::queue(site).await?.map(|queue| queue.enabled)
    };
    let scheduler_on = if site.is_console() {
        None
    } else {
        background::schedule(site).await?.map(|schedule| schedule.enabled)
    };
    let realtime_on = if site.is_console() {
        None
    } else {
        background::realtime(site).await?.map(|realtime| realtime.enabled)
    };
    let facts = Facts {
        caddy_has_entry: tokio::fs::try_exists(format!("{CADDY_SITES_DIR}/{}.caddy", site.name))
            .await
            .unwrap_or(false),
        caddy_running: shared_server::is_active("caddy").await,
        postgres_running: shared_server::is_active("postgresql").await,
        services,
        database,
        queue_on,
        scheduler_on,
        realtime_on,
    };

    Ok(rows(site, &facts))
}

pub fn rows(site: &Site, facts: &Facts) -> Vec<ServiceRow> {
    let row = |label, color, state: &str, detail: String| ServiceRow {
        label,
        color,
        state: state.to_owned(),
        detail,
        href: None,
    };
    let page = |name: &str, usable: bool| usable.then(|| format!("/sites/{}/{name}", site.name));
    // The queue, the scheduler and Realtime, like PHP's, can be turned on once the Site is set up.
    let set_up = !site.is_console() && site.setup_status == Some(SetupStatus::Succeeded);
    let mut rows = Vec::new();

    let domains = site.served_domains().len();
    rows.push(if !facts.caddy_has_entry {
        row(
            "Web server (Caddy)",
            "red",
            "No entry",
            "Caddy has no entry for this Site.".to_owned(),
        )
    } else if facts.caddy_running {
        row(
            "Web server (Caddy)",
            "green",
            "Serving",
            format!("HTTPS for {domains} {}", plural(domains, "Domain", "Domains")),
        )
    } else {
        row(
            "Web server (Caddy)",
            "red",
            "Caddy is down",
            format!("HTTPS for {domains} {}", plural(domains, "Domain", "Domains")),
        )
    });

    // A PHP Site has its own PHP-FPM, which starts PHP processes when requests come in.
    let (app, runs, waiting, waits_for) = if site.is_php() {
        (
            "PHP (its own service)",
            "Its own PHP-FPM, capped at 192 MB; PHP processes start when requests come in",
            "Not set up",
            "Starts once the Site is set up",
        )
    } else {
        (
            "App (its own service)",
            "Runs the live Release as its own service",
            "Not deployed",
            "Starts with the first Deployment",
        )
    };
    let (color, state, detail) = match facts.services.map(|services| services.app) {
        None => ("zinc", waiting, waits_for),
        Some(ServiceState::Running) => ("green", "Running", runs),
        Some(ServiceState::Restarting) => ("amber", "Restarting", runs),
        Some(ServiceState::Failed) => (
            "red",
            "Crashed",
            "It kept crashing, so the server stopped restarting it",
        ),
        Some(ServiceState::Stopped | ServiceState::Off | ServiceState::Idle) => ("red", "Stopped", runs),
        Some(ServiceState::Unknown) => ("zinc", "Unknown", "The server couldn't say just now"),
    };
    rows.push(row(app, color, state, detail.to_owned()));

    rows.push(match facts.database {
        Some(database) => {
            let connections = format!(
                "{} {}",
                database.connections,
                plural(
                    database.connections.unsigned_abs() as usize,
                    "connection",
                    "connections"
                )
            );
            if facts.postgres_running {
                row("Database (Postgres)", "green", "Running", connections)
            } else {
                row("Database (Postgres)", "red", "Postgres is down", connections)
            }
        }
        None => row(
            "Database (Postgres)",
            "zinc",
            "Not found",
            format!("No database called {}.", site.name),
        ),
    });

    if site.is_console() {
        let running = facts
            .services
            .is_some_and(|services| services.worker == ServiceState::Running);
        rows.push(row(
            "Queue worker",
            if running { "green" } else { "red" },
            if running { "Running" } else { "Stopped" },
            "Runs Site setup, Deployments and Reverts".to_owned(),
        ));
    } else {
        rows.push(ServiceRow {
            href: page("queue", set_up),
            ..pausable(
                site,
                switch(
                    "Queue",
                    facts.queue_on,
                    "Runs queued jobs, such as email, when there are some",
                ),
            )
        });
        rows.push(ServiceRow {
            href: page("scheduler", set_up),
            ..pausable(
                site,
                switch(
                    "Scheduler",
                    facts.scheduler_on,
                    "Runs the Site's scheduled tasks every minute",
                ),
            )
        });
        rows.push(ServiceRow {
            href: page("realtime", set_up),
            ..switch(
                "Realtime (Reverb)",
                facts.realtime_on,
                "Keeps browsers and apps connected for live updates",
            )
        });
    }

    // The Console keeps no files of its own.
    if !site.is_console() {
        rows.push(ServiceRow {
            href: page("storage", site.can_use_storage()),
            ..setup(
                "Storage (S3)",
                site.storage_status,
                match &site.storage_bucket {
                    Some(bucket) if site.storage_status.is_some() => format!("Bucket {bucket}"),
                    _ if site.storage_status.is_some() => "Bucket".to_owned(),
                    _ => "Optional Service".to_owned(),
                },
            )
        });
        rows.push(ServiceRow {
            href: page("cdn", site.can_use_cdn()),
            ..setup(
                "CDN (CloudFront)",
                site.cdn_status,
                match (site.cdn_status, &site.cdn_domain) {
                    (None, _) if site.can_use_cdn() => "Optional Service".to_owned(),
                    (None, _) => "Optional Service, after Storage".to_owned(),
                    (Some(_), domain) => format!("Serves {}", domain.as_deref().unwrap_or_default()),
                },
            )
        });
    }
    rows.push(ServiceRow {
        href: page("email", site.can_use_email()),
        ..setup(
            "Email (SES)",
            site.email_status,
            match site.email_status {
                None if site.is_console() => "Sends your alerts".to_owned(),
                None => "Optional Service".to_owned(),
                Some(_) => format!("Sends from {}", site.email_domains.0.join(", ")),
            },
        )
    });

    rows
}

/// A Service the Site turns on and off on the Shared Server.
fn switch(label: &'static str, on: Option<bool>, detail: &str) -> ServiceRow {
    let (color, state, detail) = match on {
        Some(true) => ("green", "On", detail),
        Some(false) => ("zinc", "Off", "Optional Service"),
        None => ("zinc", "Unknown", "The server couldn't say just now"),
    };

    ServiceRow {
        label,
        color,
        state: state.to_owned(),
        detail: detail.to_owned(),
        href: None,
    }
}

/// The row of a Service that waits while the Site is in maintenance mode.
fn pausable(site: &Site, row: ServiceRow) -> ServiceRow {
    if row.color != "green" || !site.is_in_maintenance() {
        return row;
    }

    ServiceRow {
        color: "amber",
        state: "Paused".to_owned(),
        detail: "Goes on when maintenance mode is turned off".to_owned(),
        ..row
    }
}

/// A Service the Console sets up in AWS.
fn setup(label: &'static str, status: Option<SetupStatus>, detail: String) -> ServiceRow {
    let (color, state) = match status {
        None => ("zinc", "Not set up"),
        // Not "Set up", which reads like a button for something still to do.
        Some(SetupStatus::Succeeded) => ("green", "Setup done"),
        Some(SetupStatus::Failed) => ("red", "Setup failed"),
        Some(SetupStatus::Running) => ("blue", "Setting up"),
        Some(SetupStatus::Queued) => ("zinc", "Setting up"),
    };

    ServiceRow {
        label,
        color,
        state: state.to_owned(),
        detail,
        href: None,
    }
}

fn plural(count: usize, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}
