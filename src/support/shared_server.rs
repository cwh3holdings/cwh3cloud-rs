//! Reads the Shared Server's health without root: /proc, systemd and df.

use std::time::{Duration, Instant};

use laravel::http::client;
use laravel::process;
use serde::Serialize;

/// The systemd services the Shared Server can't work without.
const SERVICES: [(&str, &str); 3] = [
    ("Postgres", "postgresql"),
    ("Caddy", "caddy"),
    ("Console worker", "cwh3-console-worker"),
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
}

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

    ServerHealth {
        uptime_seconds: read("/proc/uptime").await.as_deref().and_then(parse_uptime),
        restart_required: tokio::fs::try_exists("/var/run/reboot-required").await.unwrap_or(false),
        services,
        memory: read("/proc/meminfo").await.as_deref().and_then(parse_meminfo),
        disk: disk_usage().await,
        load: read("/proc/loadavg").await.as_deref().and_then(parse_loadavg),
        cpus: std::thread::available_parallelism().ok().map(usize::from),
    }
}

/// How a Site answers on its local port: `Some(milliseconds)` when `/up` returns 200.
pub async fn site_response_ms(port: i32) -> Option<u64> {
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
/// already points at it. A Site's Domain needs an A record with this address.
pub async fn public_ipv4() -> Option<String> {
    let url = &laravel::config().app.url;
    let host = url.split("://").nth(1)?.split(['/', ':']).next()?;
    tokio::net::lookup_host((host, 443))
        .await
        .ok()?
        .find(|address| address.is_ipv4() && !address.ip().is_loopback())
        .map(|address| address.ip().to_string())
}

async fn read(path: &str) -> Option<String> {
    tokio::fs::read_to_string(path).await.ok()
}

async fn is_active(unit: &str) -> bool {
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
}
