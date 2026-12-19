//! What the Updates page shows: whether the server's setup matches this Console Build, the
//! Ubuntu updates waiting to be installed, and the last runs of `cwh3-server-update` and
//! `cwh3-ubuntu-update`.

use laravel::process;
use laravel::time::Timestamp;
use serde::Serialize;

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
#[derive(Debug, PartialEq, Serialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub installed: String,
    pub security: bool,
}

/// The packages apt can upgrade, from its last refresh of the package lists. Security updates
/// come first.
pub async fn upgradable() -> Option<Vec<Package>> {
    let result = process::run(["apt", "list", "--upgradable"]).await.ok()?;
    result.successful().then(|| parse_upgradable(&result.output()))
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
    fn only_the_end_of_the_output_is_kept() {
        let output: String = (1..=250).map(|line| format!("line {line}\n")).collect();
        let tail = output_tail(&output);
        assert!(tail.starts_with("line 51\n"));
        assert!(tail.ends_with("line 250"));
    }
}
