//! What the Packages page shows: the optional Server Packages Sites can use, which of them are
//! installed, and the last time `cwh3-server-packages` added or removed one.

use laravel::process;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::support::server_updates::{self, field, seconds};

/// Written by `cwh3-server-packages` while it adds or removes a package and when it ends.
pub const STATUS_PATH: &str = "/var/lib/cwh3/server-packages/status";
pub const OUTPUT_PATH: &str = "/var/lib/cwh3/server-packages/output.log";
pub const UNIT: &str = "cwh3-server-packages.service";

/// A Server Package the Console can add. `key` is the name `cwh3-server-packages` takes, and
/// `apt_package` the Ubuntu package it installs.
pub struct OptionalPackage {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub apt_package: &'static str,
}

/// Every package the Console offers, in the order the page lists them. Keep it in step with
/// `check_package` in server/bin/cwh3-server-packages.
pub const PACKAGES: &[OptionalPackage] = &[
    OptionalPackage {
        key: "node",
        name: "Node.js",
        description: "Runs JavaScript, with npm. Node.js 26 LTS from NodeSource, kept up to date with Ubuntu's updates. Takes about 270 MB of disk.",
        apt_package: "nodejs",
    },
    OptionalPackage {
        key: "ffmpeg",
        name: "FFmpeg",
        description: "Converts and processes video and audio. From Ubuntu, which installs its security updates by itself. Takes about 430 MB of disk.",
        apt_package: "ffmpeg",
    },
];

pub fn find(key: &str) -> Option<&'static OptionalPackage> {
    PACKAGES.iter().find(|package| package.key == key)
}

/// One row of the Packages page.
#[derive(Debug, PartialEq, Serialize)]
pub struct PackageRow {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// The installed version, or `None` when it isn't installed.
    pub version: Option<String>,
}

/// Every optional package with the version installed, or `None` where there is no dpkg to ask.
pub async fn rows() -> Option<Vec<PackageRow>> {
    let mut command = vec!["dpkg-query", "-W", "-f=${Package} ${db:Status-Abbrev} ${Version}\n"];
    command.extend(PACKAGES.iter().map(|package| package.apt_package));
    // dpkg-query exits 1 when it has never heard of a package, and still lists the others.
    let output = process::run(command).await.ok()?.output().into_owned();

    Some(
        PACKAGES
            .iter()
            .map(|package| PackageRow {
                key: package.key,
                name: package.name,
                description: package.description,
                version: installed_version(&output, package.apt_package),
            })
            .collect(),
    )
}

/// The version dpkg lists for a fully installed package (status `ii`), from lines such as
/// `nodejs ii 26.15.1-1nodesource1`.
fn installed_version(output: &str, apt_package: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next()? == apt_package && parts.next()? == "ii")
            .then(|| parts.next().map(without_epoch))
            .flatten()
    })
}

/// `7:6.1.1-3ubuntu5` reads as `6.1.1-3ubuntu5`: the epoch only orders versions for dpkg.
fn without_epoch(version: &str) -> String {
    version
        .split_once(':')
        .map_or(version, |(_, version)| version)
        .to_owned()
}

/// The last time a package was added or removed from the Console.
#[derive(Debug, PartialEq, Serialize)]
pub struct Change {
    /// running, succeeded, failed, or interrupted when the run stopped without saying how.
    pub state: String,
    /// add or remove.
    pub action: String,
    pub package: String,
    pub started: Option<Timestamp>,
    pub finished: Option<Timestamp>,
    pub exit_code: Option<i32>,
}

/// Reads the status file. `unit_active` says whether the change still runs, so one cut short by
/// a reboot isn't shown as running forever.
pub fn last_change(status: &str, unit_active: bool) -> Option<Change> {
    let state = field(status, "state")?;
    let state = if state == "running" && !unit_active {
        "interrupted"
    } else {
        state
    };

    Some(Change {
        state: state.to_owned(),
        action: field(status, "action")?.to_owned(),
        package: field(status, "package")?.to_owned(),
        started: field(status, "started").and_then(seconds),
        finished: field(status, "finished").and_then(seconds),
        exit_code: field(status, "exit_code").and_then(|code| code.parse().ok()),
    })
}

/// The last change, with the end of its output.
pub async fn read_change() -> (Option<Change>, Option<String>) {
    let Ok(status) = tokio::fs::read_to_string(STATUS_PATH).await else {
        return (None, None);
    };
    let Some(change) = last_change(&status, server_updates::is_running(UNIT).await) else {
        return (None, None);
    };
    let output = tokio::fs::read_to_string(OUTPUT_PATH)
        .await
        .ok()
        .map(|output| server_updates::output_tail(&output));
    (Some(change), output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fully_installed_packages_have_a_version() {
        let output = "ffmpeg rc  7:6.1.1-3ubuntu5\nnodejs ii  26.15.1-1nodesource1\n";

        assert_eq!(
            installed_version(output, "nodejs").as_deref(),
            Some("26.15.1-1nodesource1")
        );
        assert_eq!(installed_version(output, "ffmpeg"), None);
        assert_eq!(
            installed_version("ffmpeg ii  7:6.1.1-3ubuntu5\n", "ffmpeg").as_deref(),
            Some("6.1.1-3ubuntu5")
        );
    }

    #[test]
    fn a_change_cut_short_reads_as_interrupted() {
        let status = "state=running\naction=add\npackage=ffmpeg\nstarted=1797200000\nfinished=\nexit_code=\n";

        let change = last_change(status, false).unwrap();
        assert_eq!(change.state, "interrupted");
        assert_eq!(change.action, "add");
        assert_eq!(change.package, "ffmpeg");
        assert_eq!(change.finished, None);
        assert_eq!(last_change(status, true).unwrap().state, "running");
    }
}
