//! Reads what `cwh3-site-queue`, `cwh3-site-schedule` and `cwh3-site-realtime` report about a
//! Site's queue worker, scheduler and Realtime.

use std::collections::HashMap;

use laravel::prelude::*;
use laravel::process::Process;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::Site;

const QUEUE_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-queue";
const SCHEDULE_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-schedule";
const REALTIME_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-realtime";

/// The Site's queue worker, from `cwh3-site-queue NAME status`.
#[derive(Debug, PartialEq, Serialize)]
pub struct QueueStatus {
    pub enabled: bool,
    /// systemd's state for the worker: `active`, `failed` and so on. It is `inactive` while the
    /// queue is on and no job is due, since the worker runs only while there are jobs.
    pub worker: String,
    /// Whether the server's queue watcher, which starts the worker, is running.
    pub watched: bool,
    /// Bytes the worker uses, while it runs.
    pub memory: Option<u64>,
    /// `QUEUE_CONNECTION` in the Site's .env, if set.
    pub connection: Option<String>,
    /// Jobs due now on the default queue, or `None` when the Site has no jobs table.
    pub waiting: Option<u64>,
    /// Failed jobs, or `None` when the Site has no failed_jobs table.
    pub failed: Option<u64>,
    /// Seconds the longest-waiting due job has waited, or `None` when none is waiting.
    pub oldest: Option<i64>,
    /// Jobs that failed in the last hour, or `None` when that can't be told.
    pub failed_last_hour: Option<u64>,
}

impl QueueStatus {
    /// What the queue is doing, in words, so `inactive` isn't read as broken. `server_updating`
    /// says whether a server update that starts the watcher is running or about to.
    pub fn describe(&self, server_updating: bool) -> &'static str {
        match self.worker.as_str() {
            _ if !self.enabled => "Off: jobs wait until it is turned on.",
            "active" => "Healthy: running jobs now.",
            "failed" => "Broken: the worker kept crashing. The server tries it again every few minutes.",
            "inactive" if self.watched => {
                "Healthy: on, with no worker running because no job is due. One starts within seconds of a job being queued."
            }
            "inactive" if server_updating => {
                "The server is being updated, which finishes by itself. Waiting jobs run right after it."
            }
            "inactive" => "Broken: the server's queue checker, which starts the worker, isn't running.",
            _ => "The worker is starting or stopping.",
        }
    }
}

/// The Site's scheduler, from `cwh3-site-schedule NAME status`.
#[derive(Debug, PartialEq, Serialize)]
pub struct ScheduleStatus {
    pub enabled: bool,
    /// systemd's state for the every-minute run: `active` while one runs.
    pub state: String,
    pub last_run: Option<Timestamp>,
    pub last_exit: Option<i32>,
}

/// The Site's Realtime, from `cwh3-site-realtime NAME status`.
#[derive(Debug, PartialEq, Serialize)]
pub struct RealtimeStatus {
    pub enabled: bool,
    /// systemd's state for the Realtime server, which every Site shares.
    pub state: String,
    /// Bytes the Realtime server uses for every Site together, while it runs.
    pub memory: Option<u64>,
    /// The Site's own open connections, while the server runs.
    pub connections: Option<u64>,
    pub max_connections: Option<u64>,
    /// `BROADCAST_CONNECTION` in the Site's .env, if set.
    pub connection: Option<String>,
    /// `REVERB_HOST` in the Site's .env, the Domain clients connect to.
    pub host: Option<String>,
    /// The app key clients connect with. It isn't secret.
    pub key: Option<String>,
}

/// The Site's queue worker, or `None` when the Shared Server couldn't report it.
pub async fn queue(site: &Site) -> laravel::Result<Option<QueueStatus>> {
    let result = Process::new(["sudo", "-n", QUEUE_SCRIPT, &site.name, "status"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| queue_status(&result.output())))
}

/// The Site's scheduler, or `None` when the Shared Server couldn't report it.
pub async fn schedule(site: &Site) -> laravel::Result<Option<ScheduleStatus>> {
    let result = Process::new(["sudo", "-n", SCHEDULE_SCRIPT, &site.name, "status"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| schedule_status(&result.output())))
}

/// The Site's Realtime, or `None` when the Shared Server couldn't report it.
pub async fn realtime(site: &Site) -> laravel::Result<Option<RealtimeStatus>> {
    let result = Process::new(["sudo", "-n", REALTIME_SCRIPT, &site.name, "status"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| realtime_status(&result.output())))
}

/// The `key=value` lines a status prints. Later lines win.
fn values(output: &str) -> HashMap<&str, &str> {
    output
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn text(values: &HashMap<&str, &str>, key: &str) -> Option<String> {
    values
        .get(key)
        .filter(|value| !value.is_empty())
        .map(|value| (*value).to_owned())
}

fn number<T: std::str::FromStr>(values: &HashMap<&str, &str>, key: &str) -> Option<T> {
    values.get(key).and_then(|value| value.parse().ok())
}

pub fn queue_status(output: &str) -> QueueStatus {
    let values = values(output);

    QueueStatus {
        enabled: values.get("enabled") == Some(&"yes"),
        worker: text(&values, "worker").unwrap_or_else(|| "unknown".to_owned()),
        watched: values.get("watcher") == Some(&"active"),
        memory: number(&values, "memory"),
        connection: text(&values, "connection"),
        waiting: number(&values, "waiting"),
        failed: number(&values, "failed"),
        oldest: number(&values, "oldest"),
        failed_last_hour: number(&values, "failed_last_hour"),
    }
}

pub fn schedule_status(output: &str) -> ScheduleStatus {
    let values = values(output);

    ScheduleStatus {
        enabled: values.get("enabled") == Some(&"yes"),
        state: text(&values, "state").unwrap_or_else(|| "unknown".to_owned()),
        last_run: number(&values, "last_run").and_then(|seconds| Timestamp::from_second(seconds).ok()),
        last_exit: number(&values, "last_exit"),
    }
}

pub fn realtime_status(output: &str) -> RealtimeStatus {
    let values = values(output);

    RealtimeStatus {
        enabled: values.get("enabled") == Some(&"yes"),
        state: text(&values, "state").unwrap_or_else(|| "unknown".to_owned()),
        memory: number(&values, "memory"),
        connections: number(&values, "connections"),
        max_connections: number(&values, "max_connections"),
        connection: text(&values, "connection"),
        host: text(&values, "host"),
        key: text(&values, "key"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_status_reads_every_value() {
        let status = queue_status(
            "enabled=yes\nworker=active\nwatcher=active\nmemory=12582912\nconnection=database\nwaiting=3\nfailed=0\noldest=42\nfailed_last_hour=0\n",
        );

        assert_eq!(
            status,
            QueueStatus {
                enabled: true,
                worker: "active".to_owned(),
                watched: true,
                memory: Some(12_582_912),
                connection: Some("database".to_owned()),
                waiting: Some(3),
                failed: Some(0),
                oldest: Some(42),
                failed_last_hour: Some(0),
            }
        );
    }

    #[test]
    fn missing_tables_and_empty_values_read_as_none() {
        let status =
            queue_status("enabled=no\nworker=inactive\nmemory=\nconnection=\nwaiting=missing\nfailed=missing\n");

        assert!(!status.enabled);
        assert!(!status.watched);
        assert_eq!(status.memory, None);
        assert_eq!(status.connection, None);
        assert_eq!(status.waiting, None);
        assert_eq!(status.failed, None);
    }

    #[test]
    fn a_worker_that_isnt_running_is_only_broken_when_nothing_will_start_it() {
        let asleep = queue_status("enabled=yes\nworker=inactive\nwatcher=active\n");
        assert!(asleep.describe(false).starts_with("Healthy: on"));

        // Between the Console's update and the server's, the watcher may not be there yet.
        let unwatched = queue_status("enabled=yes\nworker=inactive\nwatcher=inactive\n");
        assert!(unwatched.describe(true).starts_with("The server is being updated"));
        assert!(unwatched.describe(false).starts_with("Broken"));

        let off = queue_status("enabled=no\nworker=inactive\nwatcher=active\n");
        assert!(off.describe(false).starts_with("Off"));
    }

    #[test]
    fn a_schedule_status_reads_the_last_run() {
        let status = schedule_status("enabled=yes\nstate=inactive\nlast_run=1797181200\nlast_exit=1\n");

        assert!(status.enabled);
        assert_eq!(
            status.last_run.map(|time| time.to_string()).as_deref(),
            Some("2026-12-13T17:00:00Z")
        );
        assert_eq!(status.last_exit, Some(1));
        assert_eq!(
            schedule_status("enabled=no\nstate=inactive\nlast_run=\nlast_exit=\n").last_run,
            None
        );
    }
}
