//! What is using the Shared Server's memory, read without root from
//! /proc/meminfo and the cgroup files systemd keeps for each service.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

/// The server's memory, split the way the Memory page draws it. Bytes.
#[derive(Debug, PartialEq, Serialize)]
pub struct Overview {
    pub total: u64,
    pub available: u64,
    pub in_use: u64,
    pub programs: u64,
    pub shared: u64,
    pub kernel: u64,
    pub cache: u64,
    pub free: u64,
    pub other: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

/// What Linux charges one systemd service for. Bytes.
#[derive(Debug, PartialEq, Serialize)]
pub struct ServiceMemory {
    pub name: String,
    pub label: Option<String>,
    pub total: u64,
    pub programs: u64,
    pub shared: u64,
    pub cache: u64,
    pub kernel: u64,
    pub swap: Option<u64>,
}

/// The overview from /proc/meminfo, or `None` when it lacks the totals.
pub fn overview(meminfo: &str) -> Option<Overview> {
    let values: HashMap<&str, u64> = meminfo
        .lines()
        .filter_map(|line| {
            let (key, rest) = line.split_once(':')?;
            let kilobytes: u64 = rest.trim().strip_suffix(" kB")?.trim().parse().ok()?;
            Some((key, kilobytes * 1024))
        })
        .collect();
    let value = |key: &str| values.get(key).copied().unwrap_or(0);

    let total = *values.get("MemTotal")?;
    let available = *values.get("MemAvailable")?;
    let free = *values.get("MemFree")?;
    let programs = value("AnonPages");
    let shared = value("Shmem");
    let kernel = value("SUnreclaim") + value("KernelStack") + value("PageTables");
    // Cached counts tmpfs and shared memory too, which are shown on their own.
    let cache = (value("Buffers") + value("Cached")).saturating_sub(shared) + value("SReclaimable");

    Some(Overview {
        total,
        available,
        in_use: total.saturating_sub(available),
        programs,
        shared,
        kernel,
        cache,
        free,
        other: total.saturating_sub(programs + shared + kernel + cache + free),
        swap_total: value("SwapTotal"),
        swap_used: value("SwapTotal").saturating_sub(value("SwapFree")),
    })
}

/// Each service under `cgroup_root` (normally /sys/fs/cgroup), biggest first,
/// or `None` when Linux isn't counting memory per service. Every process
/// belongs to one service, so nothing is counted twice.
pub async fn services(cgroup_root: &Path) -> Option<Vec<ServiceMemory>> {
    let mut groups = vec![cgroup_root.join("user.slice"), cgroup_root.join("init.scope")];
    if let Ok(mut entries) = tokio::fs::read_dir(cgroup_root.join("system.slice")).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            if entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
                groups.push(entry.path());
            }
        }
    }

    let mut services = Vec::new();
    for group in groups {
        let Some(total) = number(&group.join("memory.current")).await else {
            continue;
        };
        let stat = tokio::fs::read_to_string(group.join("memory.stat"))
            .await
            .unwrap_or_default();
        let stat: HashMap<&str, u64> = stat
            .lines()
            .filter_map(|line| {
                let (key, value) = line.split_once(' ')?;
                Some((key, value.trim().parse().ok()?))
            })
            .collect();
        let stat = |key: &str| stat.get(key).copied().unwrap_or(0);
        let name = group.file_name().unwrap_or_default().to_string_lossy().into_owned();

        services.push(ServiceMemory {
            label: label(&name),
            name,
            total,
            programs: stat("anon"),
            shared: stat("shmem"),
            // memory.stat's file includes shared memory, which is shown on its own.
            cache: stat("file").saturating_sub(stat("shmem")),
            kernel: stat("kernel") + stat("sock"),
            swap: number(&group.join("memory.swap.current")).await,
        });
    }
    if services.is_empty() {
        return None;
    }
    services.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.name.cmp(&b.name)));

    Some(services)
}

/// A plain name for the services CWH3 Cloud runs.
fn label(unit: &str) -> Option<String> {
    let label = match unit {
        "caddy.service" => "Caddy",
        "cwh3-console.service" => "Console",
        "cwh3-console-worker.service" => "Queue worker",
        "cwh3-console-schedule.service" => "Console scheduler",
        "cwh3-queue-watcher.service" => "Sites' queue checker",
        "cwh3-reverb.service" => "Realtime server (Reverb)",
        "cwh3-backup-databases.service" => "Nightly backups",
        "postgresql.service" | "system-postgresql.slice" => "Postgres",
        "user.slice" => "Logged-in users",
        "init.scope" => "systemd",
        _ => {
            if unit.starts_with("postgresql@") {
                return Some("Postgres".to_owned());
            }
            let site = unit.strip_prefix("cwh3-site-")?.strip_suffix(".service")?;
            return Some(if let Some(site) = site.strip_suffix("-worker") {
                format!("{site}'s queue worker")
            } else if let Some(site) = site.strip_suffix("-schedule") {
                format!("{site}'s scheduler")
            } else {
                format!("Site {site}")
            });
        }
    };

    Some(label.to_owned())
}

/// A cgroup file holding one number. Swap files hold "max" or are missing when swap isn't counted.
async fn number(path: &Path) -> Option<u64> {
    tokio::fs::read_to_string(path).await.ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMINFO: &str = "MemTotal:        2000000 kB\nMemFree:          200000 kB\nMemAvailable:    1000000 kB\nBuffers:           50000 kB\nCached:           600000 kB\nSwapTotal:        500000 kB\nSwapFree:         400000 kB\nAnonPages:        700000 kB\nShmem:            100000 kB\nSReclaimable:      50000 kB\nSUnreclaim:        40000 kB\nKernelStack:       10000 kB\nPageTables:        20000 kB\n";

    #[test]
    fn the_overview_splits_meminfo_into_parts_that_add_up() {
        let overview = overview(MEMINFO).unwrap();

        assert_eq!(overview.in_use, 1_000_000 * 1024);
        assert_eq!(overview.programs, 700_000 * 1024);
        assert_eq!(overview.cache, 600_000 * 1024);
        assert_eq!(overview.kernel, 70_000 * 1024);
        assert_eq!(overview.swap_used, 100_000 * 1024);
        assert_eq!(
            overview.programs + overview.shared + overview.kernel + overview.cache + overview.free + overview.other,
            overview.total
        );
        assert_eq!(super::overview("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn sites_and_their_background_services_get_plain_names() {
        assert_eq!(label("cwh3-site-demo.service").as_deref(), Some("Site demo"));
        assert_eq!(
            label("cwh3-site-demo-worker.service").as_deref(),
            Some("demo's queue worker")
        );
        assert_eq!(label("postgresql.service").as_deref(), Some("Postgres"));
        assert_eq!(label("cwh3-console-worker.service").as_deref(), Some("Queue worker"));
        assert_eq!(
            label("cwh3-queue-watcher.service").as_deref(),
            Some("Sites' queue checker")
        );
        assert_eq!(label("ssh.service"), None);
    }

    #[tokio::test]
    async fn services_are_read_from_their_cgroups_biggest_first() {
        let root = std::env::temp_dir().join(format!("cgroup-test-{}", std::process::id()));
        for (unit, current) in [("caddy.service", "3000"), ("cwh3-site-demo.service", "9000")] {
            let dir = root.join("system.slice").join(unit);
            tokio::fs::create_dir_all(&dir).await.unwrap();
            tokio::fs::write(dir.join("memory.current"), current).await.unwrap();
            tokio::fs::write(
                dir.join("memory.stat"),
                "anon 5000\nfile 3000\nshmem 1000\nkernel 400\nsock 100\n",
            )
            .await
            .unwrap();
        }

        let services = services(&root).await.unwrap();
        tokio::fs::remove_dir_all(&root).await.unwrap();

        assert_eq!(services[0].name, "cwh3-site-demo.service");
        assert_eq!(services[0].label.as_deref(), Some("Site demo"));
        assert_eq!(services[0].cache, 2000);
        assert_eq!(services[0].kernel, 500);
        assert_eq!(services[0].swap, None);
        assert_eq!(services[1].name, "caddy.service");
    }
}
