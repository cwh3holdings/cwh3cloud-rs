use laravel::http::client;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::queue::{Queueable, job};

use crate::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, Site, console_release_commit};
use crate::support::github;

/// Runs a Deploy or a Revert through the Shared Server's root scripts, and records its log.
#[derive(Queueable)]
pub struct RunDeployment {
    pub deployment: Deployment,
}

/// What a finished Deployment made live.
struct Live {
    release: String,
    commit: String,
}

impl RunDeployment {
    /// Queues a Deploy or Revert for the worker. Returns `None` while another one is queued or
    /// running for the Site, since a Site runs one at a time.
    pub async fn queue(
        site: &Site,
        kind: DeploymentKind,
        trigger: DeploymentTrigger,
        release: Option<String>,
    ) -> laravel::Result<Option<Deployment>> {
        let is_busy = Deployment::query()
            .filter(Deployment::site_id.eq(site.id))
            .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
            .exists()
            .await?;
        if is_busy {
            return Ok(None);
        }

        let deployment = create!(Deployment {
            site_id: site.id,
            kind: kind,
            trigger: trigger,
            status: DeploymentStatus::Queued,
            release: release,
        })
        .await?;
        RunDeployment {
            deployment: deployment.clone(),
        }
        .dispatch()
        .await?;

        Ok(Some(deployment))
    }
}

#[job(timeout = 15.minutes())]
impl RunDeployment {
    async fn handle(self) -> laravel::Result<()> {
        let mut deployment = self.deployment;
        if deployment.status != DeploymentStatus::Queued {
            return Ok(());
        }
        let mut site = Site::find_or_fail(deployment.site_id).await?;
        update!(deployment {
            status: DeploymentStatus::Running,
            started_at: laravel::now()
        })
        .await?;

        let mut log = Log::default();
        let outcome = match deployment.kind {
            DeploymentKind::Deploy => deploy(&site, &mut deployment, &mut log).await,
            DeploymentKind::Revert => revert(&site, &deployment, &mut log).await,
        };

        let status = match outcome {
            Ok(live) => {
                update!(site {
                    live_release: Some(live.release.clone()),
                    live_commit: Some(live.commit),
                    deployed_at: Some(laravel::now()),
                })
                .await?;
                update!(deployment {
                    release: Some(live.release)
                })
                .await?;
                DeploymentStatus::Succeeded
            }
            Err(message) => {
                log.line(message);
                DeploymentStatus::Failed
            }
        };

        update!(deployment {
            status: status,
            output: Some(log.text),
            finished_at: Some(laravel::now()),
        })
        .await?;

        Ok(())
    }
}

#[derive(Default)]
struct Log {
    text: String,
}

impl Log {
    fn line(&mut self, line: impl AsRef<str>) {
        self.text.push_str(line.as_ref().trim_end());
        self.text.push('\n');
    }
}

async fn deploy(site: &Site, deployment: &mut Deployment, log: &mut Log) -> Result<Live, String> {
    log.line(format!(
        "Looking for the newest Build of {} from {}",
        site.repository, site.branch
    ));
    let asset = if site.is_console() {
        github::CONSOLE_BUILD_ASSET
    } else {
        github::BUILD_ASSET
    };
    let build = github::latest_build(&site.repository, asset, &site.branch)
        .await
        .map_err(|error| format!("Couldn't read the repository's releases on GitHub: {error}"))?
        .ok_or_else(|| {
            format!(
                "No Build from {branch} found. Check that {branch} is listed under `branches` in the repository's \
                 .github/workflows/build.yml, push to it and wait for the Build workflow to publish a release.",
                branch = site.branch
            )
        })?;
    log.line(format!("Found {}", build.tag));
    update!(deployment {
        build_tag: Some(build.tag.clone()),
        commit: Some(build.commit.clone())
    })
    .await
    .map_err(|error| error.to_string())?;

    let archive = download(&build.archive_url).await?;
    let expected = github::parse_checksum(&String::from_utf8_lossy(&download(&build.checksum_url).await?))
        .ok_or("The Build's checksum file is unreadable.")?;
    let actual = sha256(&archive).await?;
    if actual != expected {
        return Err("The downloaded Build doesn't match its checksum. Nothing was changed.".to_owned());
    }
    log.line(format!("Downloaded {} MB, checksum matches", archive.len() / 1_000_000));

    let command = if site.is_console() {
        ["sudo", "-n", "/opt/cwh3/bin/cwh3-console-deploy", &build.tag]
    } else {
        ["sudo", "-n", "/opt/cwh3/bin/cwh3-site-deploy", &site.name]
    };
    let result = Process::new(command)
        .input(archive)
        .timeout(10.minutes())
        .run()
        .await
        .map_err(|error| format!("The deploy script didn't finish: {error}"))?;
    log.line(result.output());
    log.line(result.error_output());
    if !result.successful() {
        return Err("The deploy failed. The previous Release is still live.".to_owned());
    }

    let release =
        last_value(&result.output(), "release=").ok_or("The deploy script didn't say which Release it made live.")?;
    Ok(Live {
        release,
        commit: build.commit,
    })
}

async fn revert(site: &Site, deployment: &Deployment, log: &mut Log) -> Result<Live, String> {
    let release = deployment.release.clone().ok_or("No Release to revert to.")?;
    log.line(format!("Switching {} back to Release {release}", site.name));

    let result = if site.is_console() {
        process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-console-revert", &release]).await
    } else {
        process::run(["sudo", "-n", "/opt/cwh3/bin/cwh3-site-revert", &site.name, &release]).await
    }
    .map_err(|error| format!("The revert script didn't finish: {error}"))?;
    log.line(result.output());
    log.line(result.error_output());
    if !result.successful() {
        return Err("The revert failed. The Release that was live is still live.".to_owned());
    }

    let commit = if site.is_console() {
        console_release_commit(&release).unwrap_or_default()
    } else {
        release
            .split_once('-')
            .map(|(_, commit)| commit.to_owned())
            .unwrap_or_default()
    };
    Ok(Live { release, commit })
}

async fn download(url: &str) -> Result<Vec<u8>, String> {
    client::get(url)
        .timeout(5.minutes())
        .ensure_successful()
        .await
        .map(|response| response.bytes().to_vec())
        .map_err(|error| format!("Couldn't download {url}: {error}"))
}

async fn sha256(bytes: &[u8]) -> Result<String, String> {
    let result = Process::new(["sha256sum"])
        .input(bytes.to_vec())
        .run()
        .await
        .map_err(|error| format!("Couldn't check the Build's checksum: {error}"))?;
    github::parse_checksum(&result.output()).ok_or_else(|| "Couldn't check the Build's checksum.".to_owned())
}

/// The value of the last `key=value` line, as the server scripts print them.
fn last_value(output: &str, key: &str) -> Option<String> {
    output
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix(key))
        .map(str::to_owned)
}
