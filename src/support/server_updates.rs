//! What the Updates page and the Dashboard's Server updates card show: whether the server's setup
//! matches this Console Build, the Ubuntu updates waiting to be installed, new releases of the
//! tools installed outside apt, and the last runs of `cwh3-server-update` and `cwh3-ubuntu-update`.

use std::time::UNIX_EPOCH;

use laravel::cache;
use laravel::prelude::*;
use laravel::process;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::support::console_queue;
use crate::support::site_environment::sha256;

/// Written by bootstrap.sh each time it runs.
pub const SETUP_PATH: &str = "/var/lib/cwh3/server-setup";
/// Written by `cwh3-server-update` while it runs and when it ends.
pub const STATUS_PATH: &str = "/var/lib/cwh3/server-update/status";
pub const OUTPUT_PATH: &str = "/var/lib/cwh3/server-update/output.log";
pub const UNIT: &str = "cwh3-server-update.service";
/// Written by `cwh3-ubuntu-update` while it installs Ubuntu's updates and when it ends.
pub const UBUNTU_STATUS_PATH: &str = "/var/lib/cwh3/ubuntu-update/status";
pub const UBUNTU_OUTPUT_PATH: &str = "/var/lib/cwh3/ubuntu-update/output.log";
pub const UBUNTU_UNIT: &str = "cwh3-ubuntu-update.service";
/// Written by `cwh3-tool-updates check` every day and after each install of the updates.
pub const TOOLS_PATH: &str = "/var/lib/cwh3/tool-updates/status";
/// Prints the counts the login banner shows ("5 updates can be applied immediately") on stderr,
/// as `<updates>;<security updates>`. They include the packages a new kernel brings with it.
const APT_CHECK: &str = "/usr/lib/update-notifier/apt-check";
/// Only the end of a run's output is shown; the whole log stays on the server.
const OUTPUT_LINES: usize = 200;

/// When bootstrap.sh last set the server up, and whether it was the bootstrap.sh in this Build.
#[derive(Debug, PartialEq, Serialize)]
pub struct Setup {
    pub applied: Option<Timestamp>,
    pub build: Option<String>,
    /// `None` when the server hasn't recorded its setup yet.
    pub matches_console: Option<bool>,
}

/// Compares the setup bootstrap.sh recorded with this Build's own bootstrap.sh.
pub fn setup(recorded: Option<&str>, own_bootstrap: Option<&str>) -> Setup {
    let value = |key: &str| recorded.and_then(|text| field(text, key));
    let matches_console = value("bootstrap_sha256")
        .zip(own_bootstrap)
        .map(|(recorded, own)| recorded == sha256(own));

    Setup {
        applied: value("applied").and_then(seconds),
        build: value("build").map(str::to_owned),
        matches_console,
    }
}

/// The last run of `cwh3-server-update` or `cwh3-ubuntu-update`.
#[derive(Debug, PartialEq, Serialize)]
pub struct Run {
    /// running, succeeded, failed, or interrupted when the run stopped without saying how.
    pub state: String,
    pub build: Option<String>,
    pub started: Option<Timestamp>,
    pub finished: Option<Timestamp>,
    pub exit_code: Option<i32>,
}

/// Reads the status file. `unit_active` says whether the run's unit is still running, so a run
/// cut short by a reboot isn't shown as running forever.
pub fn last_run(status: &str, unit_active: bool) -> Option<Run> {
    let state = field(status, "state")?;
    let state = if state == "running" && !unit_active {
        "interrupted"
    } else {
        state
    };

    Some(Run {
        state: state.to_owned(),
        build: field(status, "build")
            .filter(|build| !build.is_empty())
            .map(str::to_owned),
        started: field(status, "started").and_then(seconds),
        finished: field(status, "finished").and_then(seconds),
        exit_code: field(status, "exit_code").and_then(|code| code.parse().ok()),
    })
}

/// Whether the unit runs now.
pub async fn is_running(unit: &str) -> bool {
    crate::support::shared_server::unit_status(unit)
        .await
        .is_some_and(|status| status.state == "active" || status.state == "activating")
}

/// The job that starts a server update after the Console deploys a Build that changes the setup.
const UPDATE_JOB: &str = "UpdateServerIfChanged";

/// Whether a server update is running, or is about to start by itself because this Build changed
/// the server's setup. Until it ends, what this Build added to the server isn't there yet, which
/// needs nothing from anyone. When the setup is behind and no update is coming, this is false.
pub async fn is_updating() -> bool {
    let is_recorded_as_running = tokio::fs::read_to_string(STATUS_PATH)
        .await
        .is_ok_and(|status| field(&status, "state") == Some("running"));
    if is_recorded_as_running && is_running(UNIT).await {
        return true;
    }

    let recorded = tokio::fs::read_to_string(SETUP_PATH).await.ok();
    let own_bootstrap = tokio::fs::read_to_string("server/bootstrap.sh").await.ok();
    setup(recorded.as_deref(), own_bootstrap.as_deref()).matches_console == Some(false)
        && console_queue::has_job(UPDATE_JOB).await.unwrap_or(false)
}

/// The last run recorded in a status file, with the end of its output.
pub async fn read_run(status_path: &str, output_path: &str, unit: &str) -> (Option<Run>, Option<String>) {
    let Ok(status) = tokio::fs::read_to_string(status_path).await else {
        return (None, None);
    };
    let Some(run) = last_run(&status, is_running(unit).await) else {
        return (None, None);
    };
    let output = tokio::fs::read_to_string(output_path)
        .await
        .ok()
        .map(|output| output_tail(&output));
    (Some(run), output)
}

/// The last lines of a run's output.
pub fn output_tail(output: &str) -> String {
    let lines: Vec<&str> = output.lines().collect();
    lines[lines.len().saturating_sub(OUTPUT_LINES)..].join("\n")
}

/// An Ubuntu package with a newer version waiting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub installed: String,
    pub security: bool,
}

/// The Ubuntu updates waiting, and how many there are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    /// Security updates first.
    pub packages: Vec<Package>,
    /// The login banner's counts where the server has them, which also count the packages a new
    /// kernel brings with it, as PHP's Console shows them. Otherwise the packages listed.
    pub total: usize,
    pub security: usize,
}

/// What dpkg has installed, and the folder apt puts each refreshed package list in. One of them
/// changes whenever apt installs something or refreshes its package lists.
const APT_STATE_FILES: [&str; 2] = ["/var/lib/dpkg/status", "/var/lib/apt/lists"];

/// The packages apt can upgrade, from its last refresh of the package lists, and how many updates
/// are waiting. `None` where there is no apt to ask. The answer is kept until one of apt's files
/// changes, so the Dashboard's refresh every minute doesn't ask apt again each time.
pub async fn pending() -> Option<Pending> {
    let mut key = String::from("server:ubuntu-updates");
    for path in APT_STATE_FILES {
        let modified = tokio::fs::metadata(path).await.and_then(|meta| meta.modified()).ok();
        match modified.and_then(|at| at.duration_since(UNIX_EPOCH).ok()) {
            Some(at) => key.push_str(&format!(":{}", at.as_nanos())),
            // Without apt's files there's nothing to tell a stale answer by, so apt is asked.
            None => return work_out_pending().await,
        }
    }

    let pending: laravel::Result<Pending> = cache::remember(&key, 1.days(), async || {
        work_out_pending()
            .await
            .ok_or_else(|| laravel::Error::msg("apt couldn't list the waiting updates"))
    })
    .await;
    pending.ok()
}

async fn work_out_pending() -> Option<Pending> {
    let packages = upgradable().await?;
    let counts = match process::run([APT_CHECK]).await {
        Ok(result) if result.successful() => parse_apt_check(&result.error_output()),
        _ => None,
    };
    let (total, security) = counts.unwrap_or_else(|| {
        (
            packages.len(),
            packages.iter().filter(|package| package.security).count(),
        )
    });
    Some(Pending {
        packages,
        total,
        security,
    })
}

/// The packages apt can upgrade, from its last refresh of the package lists. Security updates
/// come first.
pub async fn upgradable() -> Option<Vec<Package>> {
    let result = process::run(["apt", "list", "--upgradable"]).await.ok()?;
    result.successful().then(|| parse_upgradable(&result.output()))
}

/// Reads apt-check's `<updates>;<security updates>`.
fn parse_apt_check(output: &str) -> Option<(usize, usize)> {
    let (total, security) = output.trim().split_once(';')?;
    Some((total.parse().ok()?, security.parse().ok()?))
}

/// A tool that bootstrap.sh installs outside apt, so Ubuntu's updates never update it.
#[derive(Debug, PartialEq, Serialize)]
pub struct Tool {
    pub name: String,
    pub label: &'static str,
    /// `None` when it isn't installed.
    pub installed: Option<String>,
    /// `None` when the newest release couldn't be found out.
    pub newest: Option<String>,
    pub has_update: bool,
}

/// The server's daily check of the tools installed outside apt.
#[derive(Debug, PartialEq, Serialize)]
pub struct Tools {
    pub checked: Option<Timestamp>,
    pub tools: Vec<Tool>,
    /// How many have a newer release.
    pub updates: usize,
}

/// The tools `cwh3-tool-updates` checks, with the names the Console shows.
const TOOL_LABELS: &[(&str, &str)] = &[("aws-cli", "AWS CLI")];

/// What `cwh3-tool-updates check` last recorded, or `None` when it hasn't run yet.
pub async fn tools() -> Option<Tools> {
    parse_tools(&tokio::fs::read_to_string(TOOLS_PATH).await.ok()?)
}

/// Reads `checked=<seconds>` and `tool=<name> <installed or none> <newest or unknown>` lines.
pub fn parse_tools(text: &str) -> Option<Tools> {
    if !text.starts_with("checked=") {
        return None;
    }
    let tools: Vec<Tool> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.strip_prefix("tool=")?.split(' ');
            let (name, installed, newest) = (parts.next()?, parts.next()?, parts.next()?);
            let label = TOOL_LABELS.iter().find(|(key, _)| *key == name)?.1;
            let installed = (installed != "none").then(|| installed.to_owned());
            let newest = (newest != "unknown").then(|| newest.to_owned());
            let has_update = newest
                .as_deref()
                .is_some_and(|newest| installed.as_deref().is_none_or(|installed| is_newer(newest, installed)));
            Some(Tool {
                name: name.to_owned(),
                label,
                installed,
                newest,
                has_update,
            })
        })
        .collect();

    Some(Tools {
        checked: field(text, "checked").and_then(seconds),
        updates: tools.iter().filter(|tool| tool.has_update).count(),
        tools,
    })
}

/// Whether version `a` is newer than `b`, comparing each number in turn: 2.44.10 is newer than 2.44.9.
fn is_newer(a: &str, b: &str) -> bool {
    let numbers = |version: &str| -> Vec<u64> { version.split('.').map(|part| part.parse().unwrap_or(0)).collect() };
    numbers(a) > numbers(b)
}

/// Everything the Dashboard's Server updates card shows.
#[derive(Debug, PartialEq, Serialize)]
pub struct Summary {
    /// Whether the server's setup matches this Console Build, or `None` when it isn't recorded.
    pub scripts_up_to_date: Option<bool>,
    /// running, succeeded, failed or interrupted, for the last server update.
    pub last_run: Option<String>,
    /// The Ubuntu updates waiting, or `None` where there is no apt to ask.
    pub ubuntu: Option<Counts>,
    /// Whether the updates are installing now.
    pub ubuntu_running: bool,
    pub tools: Option<Tools>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Counts {
    pub total: usize,
    pub security: usize,
}

pub async fn summary() -> Summary {
    let recorded = tokio::fs::read_to_string(SETUP_PATH).await.ok();
    let own_bootstrap = tokio::fs::read_to_string("server/bootstrap.sh").await.ok();
    let last_run = match tokio::fs::read_to_string(STATUS_PATH).await {
        Ok(status) => last_run(&status, is_running(UNIT).await).map(|run| run.state),
        Err(_) => None,
    };

    Summary {
        scripts_up_to_date: setup(recorded.as_deref(), own_bootstrap.as_deref()).matches_console,
        last_run,
        ubuntu: pending().await.map(|pending| Counts {
            total: pending.total,
            security: pending.security,
        }),
        ubuntu_running: is_running(UBUNTU_UNIT).await,
        tools: tools().await,
    }
}

/// Parses `apt list --upgradable` lines such as
/// `openssl/noble-updates,noble-security 3.0.13-0ubuntu3.6 amd64 [upgradable from: 3.0.13-0ubuntu3.5]`.
fn parse_upgradable(output: &str) -> Vec<Package> {
    let mut packages: Vec<Package> = output
        .lines()
        .filter_map(|line| {
            let (package, installed) = line.split_once(" [upgradable from: ")?;
            let mut parts = package.split_whitespace();
            let (name, suites) = parts.next()?.split_once('/')?;
            let version = parts.next()?;
            Some(Package {
                name: name.to_owned(),
                version: version.to_owned(),
                installed: installed.trim_end_matches(']').to_owned(),
                security: suites.split(',').any(|suite| suite.ends_with("-security")),
            })
        })
        .collect();
    packages.sort_by(|a, b| b.security.cmp(&a.security).then_with(|| a.name.cmp(&b.name)));
    packages
}

/// The packages that need a reboot to take effect, when Ubuntu says a reboot is needed.
pub async fn reboot_required() -> Option<Vec<String>> {
    if !tokio::fs::try_exists("/var/run/reboot-required").await.unwrap_or(false) {
        return None;
    }
    let packages = tokio::fs::read_to_string("/var/run/reboot-required.pkgs")
        .await
        .unwrap_or_default();
    let mut packages: Vec<String> = packages
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    packages.sort();
    packages.dedup();
    Some(packages)
}

/// When apt last refreshed its package lists on its daily timer.
pub async fn lists_refreshed() -> Option<Timestamp> {
    let modified = tokio::fs::metadata("/var/lib/apt/periodic/update-success-stamp")
        .await
        .ok()?
        .modified()
        .ok()?;
    let seconds = modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Timestamp::from_second(i64::try_from(seconds).ok()?).ok()
}

pub fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
}

pub fn seconds(text: &str) -> Option<Timestamp> {
    Timestamp::from_second(text.parse().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setup_matches_when_bootstrap_sh_is_the_same() {
        let recorded = format!(
            "bootstrap_sha256={}\napplied=1797200000\nbuild=build-0123456789ab\n",
            sha256("script")
        );

        let same = setup(Some(&recorded), Some("script"));
        assert_eq!(same.matches_console, Some(true));
        assert_eq!(same.applied.map(|at| at.as_second()), Some(1_797_200_000));
        assert_eq!(same.build.as_deref(), Some("build-0123456789ab"));

        assert_eq!(
            setup(Some(&recorded), Some("newer script")).matches_console,
            Some(false)
        );
        assert_eq!(setup(None, Some("script")).matches_console, None);
    }

    #[test]
    fn a_running_status_without_its_unit_was_interrupted() {
        let status = "state=running\nstarted=1797200000\nbuild=build-0123456789ab\nfinished=\nexit_code=\n";

        let running = last_run(status, true).unwrap();
        assert_eq!(running.state, "running");
        assert_eq!(running.finished, None);
        assert_eq!(last_run(status, false).unwrap().state, "interrupted");

        let failed = last_run("state=failed\nstarted=1\nbuild=x\nfinished=2\nexit_code=75\n", false).unwrap();
        assert_eq!((failed.state.as_str(), failed.exit_code), ("failed", Some(75)));
        assert!(last_run("", false).is_none());
    }

    #[test]
    fn upgradable_packages_put_security_updates_first() {
        let output = "Listing...\n\
            zlib1g/noble-updates 1:1.3.dfsg-3.1ubuntu2.2 amd64 [upgradable from: 1:1.3.dfsg-3.1ubuntu2.1]\n\
            openssl/noble-updates,noble-security 3.0.13-0ubuntu3.6 amd64 [upgradable from: 3.0.13-0ubuntu3.5]\n";

        let packages = parse_upgradable(output);

        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "openssl");
        assert!(packages[0].security);
        assert_eq!(packages[0].installed, "3.0.13-0ubuntu3.5");
        assert_eq!(packages[1].version, "1:1.3.dfsg-3.1ubuntu2.2");
        assert!(!packages[1].security);
    }

    #[test]
    fn apt_checks_counts_are_read_as_updates_then_security_updates() {
        assert_eq!(parse_apt_check("5;5\n"), Some((5, 5)));
        assert_eq!(parse_apt_check("12;3"), Some((12, 3)));
        assert_eq!(parse_apt_check("E: something went wrong"), None);
    }

    #[test]
    fn a_tool_has_an_update_when_its_newest_release_is_newer() {
        let tools = parse_tools("checked=1797200000\ntool=aws-cli 2.44.4 2.44.5\n").unwrap();
        assert_eq!(tools.checked.map(|at| at.as_second()), Some(1_797_200_000));
        assert_eq!(tools.updates, 1);
        assert_eq!(tools.tools[0].label, "AWS CLI");
        assert_eq!(tools.tools[0].installed.as_deref(), Some("2.44.4"));
        assert_eq!(tools.tools[0].newest.as_deref(), Some("2.44.5"));
        assert!(tools.tools[0].has_update);

        let current = parse_tools("checked=1\ntool=aws-cli 2.44.10 2.44.9\n").unwrap();
        assert_eq!(current.updates, 0);
        assert!(!current.tools[0].has_update);

        let unknown = parse_tools("checked=1\ntool=aws-cli 2.44.5 unknown\n").unwrap();
        assert_eq!(unknown.tools[0].newest, None);
        assert!(!unknown.tools[0].has_update);

        let missing = parse_tools("checked=1\ntool=aws-cli none 2.44.5\ntool=composer 2.1 2.2\n").unwrap();
        assert_eq!(missing.tools.len(), 1, "only the tools the Console knows are shown");
        assert!(missing.tools[0].has_update);

        assert!(parse_tools("").is_none());
    }

    #[test]
    fn only_the_end_of_the_output_is_kept() {
        let output: String = (1..=250).map(|line| format!("line {line}\n")).collect();
        let tail = output_tail(&output);
        assert!(tail.starts_with("line 51\n"));
        assert!(tail.ends_with("line 250"));
    }
}
