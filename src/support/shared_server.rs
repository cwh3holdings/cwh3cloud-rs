//! Reads the Shared Server's health without root: /proc, systemd and df.

use crate::config::services::SharedServer;
use crate::support::history::CURRENT_FOR_SECONDS;
use crate::support::{cpu_history, memory_history};
use std::time::{Duration, Instant};

use laravel::http::client;
use laravel::process;
use laravel::time::Timestamp;
use serde::Serialize;

/// The systemd services the Shared Server can't work without.
const SERVICES: [(&str, &str); 3] = [
    ("Postgres", "postgresql"),
    ("Caddy", "caddy"),
    ("Queue worker", "cwh3-console-worker"),
];

#[derive(Debug, Serialize)]
pub struct ServerHealth {
    pub uptime_seconds: Option<u64>,
    pub restart_required: bool,
    pub services: Vec<ServiceHealth>,
    pub memory: Option<Usage>,
    pub disk: Option<Usage>,
    pub load: Option<f64>,
    pub cpus: Option<usize>,
    pub nightly_backup: Backup,
    pub cpu_history: Recording,
    pub memory_history: Recording,
}

/// How the nightly database backup went last time, and when it runs next.
#[derive(Debug, Serialize, PartialEq)]
pub struct Backup {
    /// succeeded, failed, skipped, running, never (not run yet) or unknown.
    pub state: &'static str,
    pub last_run: Option<Timestamp>,
    pub next_run: Option<Timestamp>,
}

const BACKUP_SERVICE: &str = "cwh3-backup-databases.service";
const BACKUP_TIMER: &str = "cwh3-backup-databases.timer";
/// Written by cwh3-backup-databases when it finishes. Unlike systemd's record of the run,
/// it survives a restart.
const LAST_BACKUP: &str = "/var/lib/cwh3/last-backup";

/// Whether the server records a history (CPU or memory) every minute, and if not, the reason systemd or the
/// history file gives.
#[derive(Debug, Serialize, PartialEq)]
pub struct Recording {
    /// recording, or why not: not_installed (no timer), stopped (the timer isn't running),
    /// failing (the last run failed), unreadable (the Console can't read the history),
    /// waiting (the timer runs but no sample is recent) or unknown (systemd can't be asked).
    pub state: &'static str,
    pub last_sample: Option<Timestamp>,
    /// The last run's exit code, when it failed.
    pub exit_code: Option<i32>,
}

/// The systemd service and timer that record each history.
const CPU_UNITS: [&str; 2] = ["cwh3-cpu-history.service", "cwh3-cpu-history.timer"];
const MEMORY_UNITS: [&str; 2] = ["cwh3-memory-history.service", "cwh3-memory-history.timer"];

#[derive(Debug, Serialize)]
pub struct ServiceHealth {
    pub name: &'static str,
    pub unit: &'static str,
    pub running: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Usage {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

pub async fn health() -> ServerHealth {
    let mut services = Vec::with_capacity(SERVICES.len());
    for (name, unit) in SERVICES {
        services.push(ServiceHealth {
            name,
            unit,
            running: is_active(unit).await,
        });
    }

    let now = Timestamp::now().as_second();

    ServerHealth {
        uptime_seconds: read("/proc/uptime").await.as_deref().and_then(parse_uptime),
        restart_required: tokio::fs::try_exists("/var/run/reboot-required").await.unwrap_or(false),
        services,
        memory: read("/proc/meminfo").await.as_deref().and_then(parse_meminfo),
        disk: disk_usage().await,
        load: read("/proc/loadavg").await.as_deref().and_then(parse_loadavg),
        cpus: std::thread::available_parallelism().ok().map(usize::from),
        nightly_backup: backup().await,
        cpu_history: cpu_recording(
            tokio::fs::read_to_string(cpu_history::HISTORY_PATH).await.as_deref(),
            now,
        )
        .await,
        memory_history: memory_recording(
            tokio::fs::read_to_string(memory_history::HISTORY_PATH).await.as_deref(),
            now,
        )
        .await,
    }
}

/// Whether CPU history is being recorded, given the history file as the Console read it.
pub async fn cpu_recording(history: Result<&str, &std::io::Error>, now: i64) -> Recording {
    let last_sample = history.map(|history| cpu_history::samples(history, 0).last().map(|sample| sample.at));
    recording(CPU_UNITS, last_sample, now).await
}

/// Whether memory history is being recorded, given the history file as the Console read it.
pub async fn memory_recording(history: Result<&str, &std::io::Error>, now: i64) -> Recording {
    let last_sample = history.map(|history| memory_history::samples(history, 0).last().map(|sample| sample.at));
    recording(MEMORY_UNITS, last_sample, now).await
}

async fn recording(
    [service, timer]: [&str; 2],
    last_sample: Result<Option<i64>, &std::io::Error>,
    now: i64,
) -> Recording {
    let output = process::run([
        "systemctl",
        "show",
        service,
        timer,
        "--property=LoadState,ActiveState,Result,ExecMainStatus",
    ])
    .await
    .ok()
    .filter(|result| result.successful())
    .map(|result| result.output().to_string());
    parse_recording(output.as_deref(), last_sample.map_err(std::io::Error::kind), now)
}

/// `last_sample` is when the newest sample was taken, or why the history couldn't be read.
fn parse_recording(
    systemctl: Option<&str>,
    last_sample: Result<Option<i64>, std::io::ErrorKind>,
    now: i64,
) -> Recording {
    let last_sample_at = last_sample.ok().flatten();
    let recording = |state, exit_code| Recording {
        state,
        last_sample: last_sample_at.and_then(|at| Timestamp::from_second(at).ok()),
        exit_code,
    };
    if last_sample_at.is_some_and(|at| at >= now - CURRENT_FOR_SECONDS) {
        return recording("recording", None);
    }
    if matches!(last_sample, Err(kind) if kind != std::io::ErrorKind::NotFound) {
        return recording("unreadable", None);
    }

    // systemctl prints one block of properties per unit, in the order asked for.
    let mut blocks = systemctl.unwrap_or_default().split("\n\n");
    let (Some(service), Some(timer)) = (blocks.next(), blocks.next()) else {
        return recording("unknown", None);
    };
    let value = |block: &str, key: &str| -> Option<String> {
        block
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(|value| value.trim().to_owned())
    };
    let exit_code = value(service, "ExecMainStatus")
        .and_then(|code| code.parse().ok())
        .filter(|code| *code != 0);

    if value(timer, "LoadState").as_deref() != Some("loaded") {
        recording("not_installed", None)
    } else if value(timer, "ActiveState").as_deref() != Some("active") {
        recording("stopped", None)
    } else if value(service, "ActiveState").as_deref() == Some("failed")
        || value(service, "Result").is_some_and(|result| result != "success")
        || exit_code.is_some()
    {
        recording("failing", exit_code)
    } else {
        recording("waiting", None)
    }
}

/// How the nightly backup went, from systemd's record of its service and timer and the
/// result the backup script wrote.
pub async fn backup() -> Backup {
    // systemd prints the timer's times as dates whatever --timestamp says, in the server's
    // time zone, so TZ=UTC makes them dates in UTC.
    let output = process::Process::new([
        "systemctl",
        "show",
        BACKUP_SERVICE,
        BACKUP_TIMER,
        "--property=LoadState,ActiveState,Result,ExecMainExitTimestamp,LastTriggerUSec,NextElapseUSecRealtime",
        "--timestamp=unix",
    ])
    .env("TZ", "UTC")
    .run()
    .await
    .ok()
    .filter(|result| result.successful())
    .map(|result| result.output().to_string());
    parse_backup(output.as_deref(), read(LAST_BACKUP).await.as_deref())
}

fn parse_backup(systemctl: Option<&str>, last_backup: Option<&str>) -> Backup {
    let unknown = Backup {
        state: "unknown",
        last_run: None,
        next_run: None,
    };
    // systemctl prints one block of properties per unit, in the order asked for.
    let mut blocks = systemctl.unwrap_or_default().split("\n\n");
    let (Some(service), Some(timer)) = (blocks.next(), blocks.next()) else {
        return unknown;
    };
    let value = |block: &'static str, key: &str| -> Option<&str> {
        let block = if block == "service" { service } else { timer };
        block
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    let time = |block: &'static str, key: &str| value(block, key).and_then(parse_systemd_time);
    if value("timer", "LoadState") != Some("loaded") {
        return unknown;
    }

    let last_run = time("timer", "LastTriggerUSec");
    let finished = time("service", "ExecMainExitTimestamp");
    let recorded = last_backup.and_then(parse_last_backup);
    let active = value("service", "ActiveState");

    let state = if matches!(active, Some("activating" | "active")) {
        "running"
    } else if let Some((result, _)) = recorded {
        result
    } else if active == Some("failed")
        || (finished.is_some() && value("service", "Result").is_some_and(|r| r != "success"))
    {
        "failed"
    } else if finished.is_some() {
        "succeeded"
    } else if last_run.is_some() {
        // The timer fired before the last restart, and systemd has forgotten how the run went.
        "unknown"
    } else {
        "never"
    };

    Backup {
        state,
        last_run: last_run.or(recorded.and_then(|(_, at)| at)).or(finished),
        next_run: time("timer", "NextElapseUSecRealtime"),
    }
}

/// A time as systemctl shows it: `@1797186942`, or `Thu 2026-12-17 03:12:58 UTC`.
fn parse_systemd_time(stamp: &str) -> Option<Timestamp> {
    if let Some(seconds) = stamp.strip_prefix('@') {
        return Timestamp::from_second(seconds.parse().ok()?).ok();
    }
    let mut parts = stamp.split_whitespace();
    let (_weekday, date, time, zone) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if zone != "UTC" || parts.next().is_some() {
        return None;
    }
    format!("{date}T{time}Z").parse().ok()
}

/// `result=` and `finished=` from the file the backup script writes.
fn parse_last_backup(text: &str) -> Option<(&'static str, Option<Timestamp>)> {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    let result = match value("result")? {
        "succeeded" => "succeeded",
        "failed" => "failed",
        "skipped" => "skipped",
        _ => return None,
    };
    Some((result, value("finished").and_then(|at| at.parse().ok())))
}

/// How a Site answers on its local port: `Some(milliseconds)` when `/up` returns 200.
pub async fn site_response_ms(port: i32) -> Option<u64> {
    // A Site still being set up has no port yet.
    if port <= 0 {
        return None;
    }
    let started = Instant::now();
    let response = client::get(format!("http://127.0.0.1:{port}/up"))
        .timeout(Duration::from_secs(2))
        .await
        .ok()?;
    response
        .status()
        .is_success()
        .then(|| started.elapsed().as_millis().try_into().unwrap_or(u64::MAX))
}

/// The Shared Server's public IPv4 address, found by looking up the Console's own domain, which
/// already points at it, unless `SHARED_SERVER_IP` says otherwise. A Site's Domain needs an A record with this address.
pub async fn public_ipv4() -> Option<String> {
    if let Some(ip) = laravel::config()
        .section::<SharedServer>()
        .ip
        .clone()
        .filter(|ip| !ip.is_empty())
    {
        return Some(ip);
    }
    let host = console_domain()?;
    tokio::net::lookup_host((host.as_str(), 443))
        .await
        .ok()?
        .find(|address| address.is_ipv4() && !address.ip().is_loopback())
        .map(|address| address.ip().to_string())
}

/// The Console's own domain, from `APP_URL`.
pub fn console_domain() -> Option<String> {
    let url = &laravel::config().app.url;
    let host = url.split("://").nth(1)?.split(['/', ':']).next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The ssh command that logs into the Shared Server from the user's own computer, or `None`
/// when its IP address is unknown.
pub async fn login_command() -> Option<String> {
    let ip = public_ipv4().await?;
    let config = laravel::config().section::<SharedServer>().clone();
    Some(format!("ssh -i {} {}@{ip}", config.ssh_key, config.ssh_user))
}

/// A systemd service's state ("active", "failed", "missing", ...) and, while
/// it is active, when it started.
#[derive(Debug, PartialEq, Serialize)]
pub struct UnitStatus {
    pub state: String,
    pub since: Option<Timestamp>,
    /// What Linux charges the service for, in bytes.
    pub memory: Option<u64>,
}

/// How a systemd service is doing, or `None` when systemd can't be asked.
pub async fn unit_status(unit: &str) -> Option<UnitStatus> {
    let result = process::run([
        "systemctl",
        "show",
        unit,
        "--property=ActiveState,ActiveEnterTimestamp,LoadState",
        "--timestamp=unix",
    ])
    .await
    .ok()?;
    let memory = read(&format!("/sys/fs/cgroup/system.slice/{unit}/memory.current"))
        .await
        .and_then(|bytes| bytes.trim().parse().ok());

    parse_unit_status(&result.output(), memory)
}

fn parse_unit_status(output: &str, memory: Option<u64>) -> Option<UnitStatus> {
    let value = |key: &str| {
        output
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
    };
    let state = if value("LoadState") == Some("not-found") {
        "missing"
    } else {
        value("ActiveState")?
    };
    let since = value("ActiveEnterTimestamp")
        .and_then(|stamp| stamp.strip_prefix('@')?.parse().ok())
        .and_then(|seconds| Timestamp::from_second(seconds).ok());

    Some(UnitStatus {
        state: state.to_owned(),
        since: since.filter(|_| state == "active"),
        memory: memory.filter(|_| state == "active"),
    })
}

async fn read(path: &str) -> Option<String> {
    tokio::fs::read_to_string(path).await.ok()
}

/// Whether a systemd service is running.
pub async fn is_active(unit: &str) -> bool {
    process::run(["systemctl", "is-active", "--quiet", unit])
        .await
        .is_ok_and(|result| result.successful())
}

async fn disk_usage() -> Option<Usage> {
    let result = process::run(["df", "-B1", "--output=size,used", "/"]).await.ok()?;
    parse_df(&result.output())
}

fn parse_uptime(text: &str) -> Option<u64> {
    let seconds: f64 = text.split_whitespace().next()?.parse().ok()?;
    Some(seconds as u64)
}

fn parse_loadavg(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

fn parse_meminfo(text: &str) -> Option<Usage> {
    let kilobytes = |key: &str| -> Option<u64> {
        text.lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let total = kilobytes("MemTotal:")? * 1024;
    let available = kilobytes("MemAvailable:")? * 1024;
    Some(Usage {
        used_bytes: total.saturating_sub(available),
        total_bytes: total,
    })
}

fn parse_df(text: &str) -> Option<Usage> {
    let mut numbers = text
        .lines()
        .nth(1)?
        .split_whitespace()
        .map(|value| value.parse::<u64>());
    let total_bytes = numbers.next()?.ok()?;
    let used_bytes = numbers.next()?.ok()?;
    Some(Usage {
        used_bytes,
        total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_consoles_worker_is_called_queue_worker_as_in_php() {
        assert!(SERVICES.contains(&("Queue worker", "cwh3-console-worker")));
    }

    #[test]
    fn a_units_state_start_and_memory_are_read_from_systemctl() {
        let started = Timestamp::from_second(1_797_186_942).unwrap();
        assert_eq!(
            parse_unit_status(
                "LoadState=loaded\nActiveState=active\nActiveEnterTimestamp=@1797186942\n",
                Some(4096)
            ),
            Some(UnitStatus {
                state: "active".to_owned(),
                since: Some(started),
                memory: Some(4096)
            })
        );
        assert_eq!(
            parse_unit_status("LoadState=not-found\nActiveState=inactive\n", None)
                .unwrap()
                .state,
            "missing"
        );
        let failed = parse_unit_status("ActiveState=failed\nActiveEnterTimestamp=@1797186942\n", Some(1)).unwrap();
        assert_eq!((failed.since, failed.memory), (None, None));
    }

    #[test]
    fn the_nightly_backup_state_comes_from_systemd_and_the_recorded_result() {
        let timer =
            "LoadState=loaded\nActiveState=active\nLastTriggerUSec=@1797186942\nNextElapseUSecRealtime=@1797273342\n";
        let ran = format!(
            "LoadState=loaded\nActiveState=inactive\nResult=success\nExecMainExitTimestamp=@1797187000\n\n{timer}"
        );
        let backup = parse_backup(Some(&ran), Some("finished=2026-12-15T03:00:00Z\nresult=failed\n"));
        assert_eq!(backup.state, "failed");
        assert_eq!(backup.last_run, Timestamp::from_second(1_797_186_942).ok());
        assert_eq!(backup.next_run, Timestamp::from_second(1_797_273_342).ok());
        assert_eq!(parse_backup(Some(&ran), None).state, "succeeded");

        let running = format!("LoadState=loaded\nActiveState=activating\n\n{timer}");
        assert_eq!(
            parse_backup(Some(&running), Some("result=succeeded\n")).state,
            "running"
        );

        let never =
            "LoadState=loaded\nActiveState=inactive\nExecMainExitTimestamp=\n\nLoadState=loaded\nLastTriggerUSec=\n";
        assert_eq!(parse_backup(Some(never), None).state, "never");
        let forgotten = format!("LoadState=loaded\nActiveState=inactive\n\n{timer}");
        assert_eq!(parse_backup(Some(&forgotten), None).state, "unknown");

        let missing = "LoadState=not-found\n\nLoadState=not-found\n";
        assert_eq!(parse_backup(Some(missing), Some("result=succeeded\n")).state, "unknown");
        assert_eq!(parse_backup(None, None).state, "unknown");

        let recorded = parse_backup(
            Some(&forgotten.replace("LastTriggerUSec=@1797186942", "LastTriggerUSec=")),
            Some("finished=2026-12-15T03:00:00Z\nresult=skipped\n"),
        );
        assert_eq!(recorded.state, "skipped");
        assert_eq!(recorded.last_run, "2026-12-15T03:00:00Z".parse().ok());
    }

    #[test]
    fn the_timer_times_are_read_as_systemctl_prints_them() {
        let timer = "LoadState=loaded\nActiveState=active\nNextElapseUSecRealtime=Thu 2026-12-17 03:12:58 UTC\nLastTriggerUSec=Wed 2026-12-16 03:05:00 UTC\n";
        let ran = format!(
            "LoadState=loaded\nActiveState=inactive\nResult=success\nExecMainExitTimestamp=@1797187000\n\n{timer}"
        );
        let backup = parse_backup(Some(&ran), Some("finished=2026-12-16T03:05:02Z\nresult=succeeded\n"));
        assert_eq!(backup.state, "succeeded");
        assert_eq!(backup.last_run, "2026-12-16T03:05:00Z".parse().ok());
        assert_eq!(backup.next_run, "2026-12-17T03:12:58Z".parse().ok());
        assert_eq!(parse_systemd_time("Thu 2026-12-17 03:12:58 PST"), None);
        assert_eq!(parse_systemd_time(""), None);
    }

    #[test]
    fn reads_proc_and_df_output() {
        assert_eq!(parse_uptime("1234567.89 2000.00\n"), Some(1_234_567));
        assert_eq!(parse_loadavg("0.42 0.30 0.20 1/200 999\n"), Some(0.42));
        assert_eq!(
            parse_meminfo("MemTotal:        1000 kB\nMemFree:          100 kB\nMemAvailable:     400 kB\n"),
            Some(Usage {
                used_bytes: 600 * 1024,
                total_bytes: 1000 * 1024
            })
        );
        assert_eq!(
            parse_df("    1B-blocks       Used\n41555521536 5368709120\n"),
            Some(Usage {
                used_bytes: 5_368_709_120,
                total_bytes: 41_555_521_536
            })
        );
        assert_eq!(parse_meminfo("garbage"), None);
        assert_eq!(parse_df(""), None);
    }

    #[test]
    fn recording_says_why_no_recent_sample_was_taken() {
        let systemd = |service: &str, timer: &str| format!("{service}\n\n{timer}\n");
        let ok = "LoadState=loaded\nActiveState=inactive\nResult=success\nExecMainStatus=0";
        let timer = "LoadState=loaded\nActiveState=active";
        let state = |systemctl: Option<&str>, last_sample| parse_recording(systemctl, last_sample, 1200).state;

        let recording = parse_recording(Some(&systemd(ok, timer)), Ok(Some(1100)), 1200);
        assert_eq!(
            (recording.state, recording.last_sample.map(|at| at.as_second())),
            ("recording", Some(1100))
        );

        let missing = "LoadState=not-found\nActiveState=inactive";
        assert_eq!(
            state(Some(&systemd(missing, missing)), Err(std::io::ErrorKind::NotFound)),
            "not_installed"
        );
        assert_eq!(
            state(Some(&systemd(ok, "LoadState=loaded\nActiveState=inactive")), Ok(None)),
            "stopped"
        );
        let failed = "LoadState=loaded\nActiveState=failed\nResult=exit-code\nExecMainStatus=1";
        let failing = parse_recording(Some(&systemd(failed, timer)), Ok(Some(100)), 1200);
        assert_eq!((failing.state, failing.exit_code), ("failing", Some(1)));
        assert_eq!(
            state(Some(&systemd(ok, timer)), Err(std::io::ErrorKind::PermissionDenied)),
            "unreadable"
        );
        assert_eq!(state(Some(&systemd(ok, timer)), Ok(None)), "waiting");
        assert_eq!(state(None, Ok(None)), "unknown");
    }
}
