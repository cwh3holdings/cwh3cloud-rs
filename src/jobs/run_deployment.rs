use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::Timestamp;

use crate::jobs::UpdateServerIfChanged;
use crate::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, Site, console_release_commit};
use crate::support::{console_update, github, newest_build};

/// Runs a Deploy or a Revert through the Shared Server's root scripts, and records its log.
///
/// A Deploy from a push waits for GitHub Actions to publish the pushed commit's Build, for up to
/// [`BUILD_WAIT_MINUTES`]. Deployments of one Site run one at a time, in the order they were made.
#[derive(Queueable)]
pub struct RunDeployment {
    pub deployment: Deployment,
}

/// How long a Deploy from a push waits for its Build before failing.
pub const BUILD_WAIT_MINUTES: i64 = 30;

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

#[job(retry_for = 45.minutes(), max_errors = 1, timeout = 15.minutes())]
impl RunDeployment {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let Some(mut deployment) = Deployment::find(self.deployment.id).await? else {
            return Ok(());
        };
        if deployment.status != DeploymentStatus::Queued {
            return Ok(());
        }
        let mut site = Site::find_or_fail(deployment.site_id).await?;
        if waits_for_earlier(&deployment).await? {
            attempt.release(15.seconds());
            return Ok(());
        }
        site.sync_console_release().await?;

        let mut log = Log::default();
        let build = match deployment.kind {
            DeploymentKind::Deploy => match find_build(&site, &deployment, &mut log).await {
                Ok(Some(build)) => Ok(Some(build)),
                Ok(None) => {
                    let waited = Timestamp::now().as_second() - deployment.created_at.as_second();
                    if waited < BUILD_WAIT_MINUTES * 60 {
                        update!(deployment { output: Some(log.text) }).await?;
                        attempt.release(15.seconds());
                        return Ok(());
                    }
                    Err(format!(
                        "No Build of this commit was published within {BUILD_WAIT_MINUTES} minutes. Check the \
                         Build workflow's run in the repository's Actions tab, then press Deploy."
                    ))
                }
                Err(message) => Err(message),
            },
            DeploymentKind::Revert => Ok(None),
        };

        update!(deployment {
            status: DeploymentStatus::Running,
            started_at: laravel::now()
        })
        .await?;

        let outcome = match (deployment.kind, build) {
            (_, Err(message)) => Err(message),
            (DeploymentKind::Deploy, Ok(Some((repository, build)))) => {
                deploy(&site, &mut deployment, repository, build, &mut log).await
            }
            (DeploymentKind::Deploy, Ok(None)) => Err("No Build to deploy.".to_owned()),
            (DeploymentKind::Revert, _) => revert(&site, &deployment, &mut log).await,
        };

        let status = match outcome {
            Ok(live) if site.live_release.as_deref() == Some(live.release.as_str()) => {
                update!(deployment {
                    release: Some(live.release)
                })
                .await?;
                DeploymentStatus::Succeeded
            }
            Ok(live) => {
                update!(site {
                    live_release: Some(live.release.clone()),
                    live_commit: Some(live.commit),
                    deployed_at: Some(laravel::now()),
                })
                .await?;
                if site.is_console() {
                    console_update::forget().await;
                    // The new Build checks, once it is running, whether its server setup differs.
                    UpdateServerIfChanged.dispatch().delay(1.minutes()).await?;
                } else {
                    newest_build::forget(&site).await;
                }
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

/// Whether another of the Site's Deployments is running, or was queued before this one.
async fn waits_for_earlier(deployment: &Deployment) -> laravel::Result<bool> {
    let running = Deployment::query()
        .filter(Deployment::site_id.eq(deployment.site_id))
        .filter(Deployment::status.eq(DeploymentStatus::Running))
        .exists()
        .await?;
    let queued_before = Deployment::query()
        .filter(Deployment::site_id.eq(deployment.site_id))
        .filter(Deployment::status.eq(DeploymentStatus::Queued))
        .filter(Deployment::id.lt(deployment.id))
        .exists()
        .await?;

    Ok(running || queued_before)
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

/// The Build a Deploy installs: the pushed commit's for a Deploy from a push, otherwise the newest
/// from the Site's branch. `None` while GitHub Actions hasn't published the pushed commit's Build.
async fn find_build(
    site: &Site,
    deployment: &Deployment,
    log: &mut Log,
) -> Result<Option<(github::Repository, github::Build)>, String> {
    let asset = if site.is_console() {
        github::CONSOLE_BUILD_ASSET
    } else {
        github::BUILD_ASSET
    };
    let repository = if site.is_console() {
        console_repository(&site.repository, log).await
    } else {
        github::Repository::connect(&site.repository)
            .await
            .map_err(|error| format!("Couldn't read {} through the GitHub App: {error}", site.repository))?
    };

    if let Some(commit) = deployment.commit.as_deref() {
        log.line(format!(
            "Waiting for GitHub Actions to publish the Build of {commit} from {}",
            site.branch
        ));
        let build = repository
            .build_of(commit, asset, &site.branch)
            .await
            .map_err(|error| format!("Couldn't read the repository's releases on GitHub: {error}"))?;
        return Ok(build.map(|build| (repository, build)));
    }

    log.line(format!(
        "Looking for the newest Build of {} from {}",
        site.repository, site.branch
    ));
    let build = repository
        .latest_build(asset, &site.branch)
        .await
        .map_err(|error| format!("Couldn't read the repository's releases on GitHub: {error}"))?
        .ok_or_else(|| {
            format!(
                "No Build from {branch} found. Check that {branch} is listed under `branches` in the repository's \
                 .github/workflows/build.yml, push to it and wait for the Build workflow to publish a release.",
                branch = site.branch
            )
        })?;

    Ok(Some((repository, build)))
}

/// The Console's own repository, through the GitHub App where it's installed there, otherwise
/// read as a public repository. Its Builds are public, so the Console can update itself before an
/// App exists, and on servers whose App belongs to an account that doesn't own the repository.
async fn console_repository(name: &str, log: &mut Log) -> github::Repository {
    if github::is_configured() {
        match github::Repository::connect(name).await {
            Ok(repository) => return repository,
            Err(error) => log.line(format!(
                "The GitHub App can't read {name} ({error}), so reading its public releases instead"
            )),
        }
    }

    github::Repository::public(name)
}

async fn deploy(
    site: &Site,
    deployment: &mut Deployment,
    repository: github::Repository,
    build: github::Build,
    log: &mut Log,
) -> Result<Live, String> {
    log.line(format!("Found {}", build.tag));
    update!(deployment {
        build_tag: Some(build.tag.clone()),
        commit: Some(build.commit.clone())
    })
    .await
    .map_err(|error| error.to_string())?;

    // A Console Release is named after its Build, so the same Build can't be installed twice.
    if site.is_console() && site.live_release.as_deref() == Some(build.tag.as_str()) {
        log.line(format!(
            "{} is already live, so there is nothing to install.",
            build.tag
        ));
        return Ok(Live {
            release: build.tag,
            commit: build.commit,
        });
    }

    let archive = download(&repository, &build.archive_url).await?;
    let expected = github::parse_checksum(&String::from_utf8_lossy(
        &download(&repository, &build.checksum_url).await?,
    ))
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

async fn download(repository: &github::Repository, url: &str) -> Result<Vec<u8>, String> {
    repository
        .download(url)
        .await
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
