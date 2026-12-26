//! Whether a Site's app and queue worker are running, read from systemd, so the Console can say
//! plainly when one isn't. systemd restarts a crashed service a few times; if it keeps crashing,
//! systemd stops trying and the service stays down until it's started again.

use laravel::process;
use serde::Serialize;

use crate::models::{SetupStatus, Site};

/// How one of a Site's services is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    Running,
    /// It exited and systemd is about to start it again, or it's still starting.
    Restarting,
    /// It kept crashing, so systemd stopped restarting it.
    Failed,
    /// It should run but isn't, and systemd isn't restarting it.
    Stopped,
    /// A Site's queue worker that is on and has no jobs, so it isn't running and uses no memory.
    /// The server's queue watcher starts it when a job is due.
    Idle,
    /// It's turned off, as a queue worker is until the Site uses a queue.
    Off,
    /// systemd couldn't be asked.
    Unknown,
}

impl ServiceState {
    pub fn is_down(self) -> bool {
        matches!(self, Self::Failed | Self::Stopped)
    }
}

/// A Site's app and its queue worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Services {
    pub app: ServiceState,
    pub worker: ServiceState,
}

/// Starts a Site's queue worker when a job is due (`server/bin/cwh3-queue-watcher`).
const QUEUE_WATCHER: &str = "cwh3-queue-watcher.service";

/// The systemd units that run a Site's app and its queue worker.
pub fn units(site: &Site) -> (String, String) {
    if site.is_console() {
        (
            "cwh3-console.service".to_owned(),
            "cwh3-console-worker.service".to_owned(),
        )
    } else {
        (
            format!("cwh3-site-{}.service", site.name),
            format!("cwh3-site-{}-worker.service", site.name),
        )
    }
}

/// How the Site's services are doing, or `None` while there is nothing to run: until a Rust Site's
/// first Deployment, or until a PHP Site, which starts with a placeholder page, is set up, and
/// while the Site is offline.
pub async fn of(site: &Site) -> Option<Services> {
    let shows_placeholder = site.is_php() && site.setup_status == Some(SetupStatus::Succeeded);
    if site.is_offline() || (site.live_release.is_none() && !site.is_console() && !shows_placeholder) {
        return None;
    }
    let (app, worker) = units(site);
    let output = process::run([
        "systemctl",
        "show",
        app.as_str(),
        worker.as_str(),
        QUEUE_WATCHER,
        "--property=Id,ActiveState,SubState,UnitFileState,Result",
    ])
    .await
    .ok()
    .filter(|result| result.successful())
    .map(|result| result.output().to_string());

    let Some(output) = output else {
        return Some(Services {
            app: ServiceState::Unknown,
            worker: ServiceState::Unknown,
        });
    };

    Some(Services {
        app: state_of(&output, &app),
        worker: if site.is_console() {
            state_of(&output, &worker)
        } else {
            worker_state(&output, &worker)
        },
    })
}

/// How a Site's queue worker is doing. It runs only while there are jobs, so not running is fine
/// as long as the queue watcher is there to start it.
fn worker_state(output: &str, worker: &str) -> ServiceState {
    match state_of(output, worker) {
        // Turned off, and its last job took too long to finish, so systemd ended it.
        ServiceState::Failed if !is_enabled(output, worker) => ServiceState::Off,
        ServiceState::Stopped if state_of(output, QUEUE_WATCHER) == ServiceState::Running => ServiceState::Idle,
        state => state,
    }
}

/// Reads one unit's block from `systemctl show` output that lists several, one block per unit.
fn state_of(output: &str, unit: &str) -> ServiceState {
    let value = |key| value(output, unit, key).unwrap_or_default();

    match (value("ActiveState"), value("SubState")) {
        ("active", "running" | "exited") => ServiceState::Running,
        ("active", _) | ("activating" | "reloading", _) => ServiceState::Restarting,
        ("failed", _) => ServiceState::Failed,
        ("inactive" | "deactivating", _) if is_enabled(output, unit) => ServiceState::Stopped,
        ("inactive" | "deactivating", _) => ServiceState::Off,
        _ => ServiceState::Unknown,
    }
}

/// Whether the unit is turned on.
fn is_enabled(output: &str, unit: &str) -> bool {
    matches!(
        value(output, unit, "UnitFileState"),
        Some("enabled" | "enabled-runtime" | "static")
    )
}

/// One property from the unit's block, or `None` when there is no such block or property.
fn value<'a>(output: &'a str, unit: &str, key: &str) -> Option<&'a str> {
    output
        .split("\n\n")
        .find(|block| block.lines().any(|line| line.trim() == format!("Id={unit}")))?
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "cwh3-site-demo.service";
    const WORKER: &str = "cwh3-site-demo-worker.service";

    fn show(app: &str, worker: &str) -> String {
        format!("Id={APP}\n{app}\n\nId={WORKER}\n{worker}\n")
    }

    #[test]
    fn reads_each_units_state_from_its_own_block() {
        let output = show(
            "ActiveState=active\nSubState=running\nUnitFileState=enabled\nResult=success",
            "ActiveState=inactive\nSubState=dead\nUnitFileState=disabled\nResult=success",
        );

        assert_eq!(state_of(&output, APP), ServiceState::Running);
        assert_eq!(state_of(&output, WORKER), ServiceState::Off);
    }

    #[test]
    fn a_unit_systemd_gave_up_on_is_failed() {
        let output = show(
            "ActiveState=failed\nSubState=failed\nUnitFileState=enabled\nResult=start-limit-hit",
            "ActiveState=activating\nSubState=auto-restart\nUnitFileState=enabled\nResult=exit-code",
        );

        assert_eq!(state_of(&output, APP), ServiceState::Failed);
        assert_eq!(state_of(&output, WORKER), ServiceState::Restarting);
    }

    #[test]
    fn an_enabled_unit_that_isnt_running_is_stopped() {
        let output = show(
            "ActiveState=inactive\nSubState=dead\nUnitFileState=enabled\nResult=success",
            "",
        );

        assert_eq!(state_of(&output, APP), ServiceState::Stopped);
        assert!(ServiceState::Stopped.is_down());
        assert_eq!(state_of("", WORKER), ServiceState::Unknown);
    }

    #[test]
    fn a_worker_without_jobs_is_idle_only_while_the_watcher_runs() {
        let asleep = "ActiveState=inactive\nSubState=dead\nUnitFileState=enabled\nResult=success";
        let watcher = |state: &str| format!("{}\nId={QUEUE_WATCHER}\n{state}\n", show("", asleep));

        let watched = watcher("ActiveState=active\nSubState=running\nUnitFileState=enabled");
        assert_eq!(worker_state(&watched, WORKER), ServiceState::Idle);
        assert!(!ServiceState::Idle.is_down());

        let unwatched = watcher("ActiveState=failed\nSubState=failed\nUnitFileState=enabled");
        assert_eq!(worker_state(&unwatched, WORKER), ServiceState::Stopped);
        assert_eq!(worker_state(&show("", asleep), WORKER), ServiceState::Stopped);
    }

    #[test]
    fn a_worker_that_is_off_stays_off() {
        let output = show(
            "",
            "ActiveState=failed\nSubState=failed\nUnitFileState=disabled\nResult=timeout",
        );

        assert_eq!(worker_state(&output, WORKER), ServiceState::Off);
    }
}
