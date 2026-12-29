use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::Timestamp;

use super::{set_up_site, switch_site_here};
use crate::http::handlers::domains;
use crate::jobs::RunDeployment;
use crate::models::{Deployment, DeploymentKind, DeploymentStatus, DeploymentTrigger, SetupStatus, Site, SiteMove};
use crate::support::site_move::{self, Answer, CheckState, Facts, Handover};
use crate::support::{github, site_environment};

const RECEIVE_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-receive";

/// How soon to ask again whether the other server has finished its copy.
const ASK_AGAIN_SECONDS: i64 = 10;

/// Makes a trial copy of a Site that is moving here: asks the other Console for a fresh copy,
/// creates the Site on this server, loads its `.env`, database and files, and deploys the commit
/// that is live there. The Site keeps running on the other server, and nothing in DNS or AWS
/// changes. Its queue and scheduler stay off here, so no job runs twice.
///
/// Safe to run again: the trial copy is then replaced with a newer one. Switching visitors over
/// starts that way too, with the Site paused on the other server first (`SwitchSiteHere`).
#[derive(Queueable)]
pub struct CopySiteHere {
    pub site_move: SiteMove,
}

impl CopySiteHere {
    /// Queues a fresh copy, unless one is being made.
    pub async fn queue(site_move: &mut SiteMove) -> laravel::Result<()> {
        if site_move.is_copying() {
            return Ok(());
        }
        update!(site_move {
            copy_status: Some(SetupStatus::Queued),
            copy_output: String::new(),
            copy_started_at: Some(laravel::now()),
            handover_asked: false,
        })
        .await?;
        CopySiteHere {
            site_move: site_move.clone(),
        }
        .dispatch()
        .await?;

        Ok(())
    }
}

#[job(retry_for = 2.hours(), max_errors = 1, timeout = 60.minutes())]
impl CopySiteHere {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let Some(mut site_move) = SiteMove::find(self.site_move.id).await? else {
            return Ok(());
        };
        if site_move.copy_status == Some(SetupStatus::Running) {
            // Only one job makes the copy, so an earlier try of this one was cut off.
            let line = "Copying was cut off, maybe because the Console restarted. Start again.";
            return finish(&mut site_move, SetupStatus::Failed, line).await;
        }
        if site_move.copy_status != Some(SetupStatus::Queued) {
            return Ok(());
        }

        let handover = match handover(&mut site_move).await? {
            Ok(Some(handover)) => handover,
            Ok(None) => {
                attempt.release(ASK_AGAIN_SECONDS.seconds());
                return Ok(());
            }
            Err(reason) => return finish(&mut site_move, SetupStatus::Failed, &reason).await,
        };
        update!(site_move {
            copy_status: Some(SetupStatus::Running)
        })
        .await?;

        match load(&mut site_move, &handover).await? {
            Ok(()) => {
                let seconds = site_move
                    .copy_started_at
                    .map_or(0, |started| Timestamp::now().as_second() - started.as_second());
                let line = format!("Copied in {seconds} seconds. Deploying it now.");
                finish(&mut site_move, SetupStatus::Succeeded, &line).await
            }
            Err(reason) => finish(&mut site_move, SetupStatus::Failed, &reason).await,
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let Some(mut site_move) = SiteMove::find(self.site_move.id).await? else {
            return Ok(());
        };
        if site_move.is_copying() {
            finish(
                &mut site_move,
                SetupStatus::Failed,
                &format!("Copying stopped: {error}"),
            )
            .await?;
        }

        Ok(())
    }
}

/// The other server's copy, or `None` while it is being made.
async fn handover(site_move: &mut SiteMove) -> laravel::Result<Result<Option<Handover>, String>> {
    if !site_move.handover_asked {
        if let Err(reason) = site_move::start_handover(site_move, site_move.is_switching()).await {
            return Ok(Err(reason));
        }
        update!(site_move { handover_asked: true }).await?;
        let line = format!("Asked {} for a fresh copy.", site_move.from_console);
        log(site_move, &line).await?;
        return Ok(Ok(None));
    }

    Ok(site_move::handover(site_move).await)
}

/// Everything on this server. `Err` holds what went wrong.
async fn load(site_move: &mut SiteMove, handover: &Handover) -> laravel::Result<Result<(), String>> {
    let facts = match site_move::ask(site_move).await {
        Answer::Approved { facts, .. } => facts,
        _ => {
            return Ok(Err(format!(
                "{} didn't say what the Site needs.",
                site_move.from_console
            )));
        }
    };
    // Something may have changed since the page was looked at.
    let checks = site_move::checks(site_move, &facts).await?;
    if let Some(check) = checks.iter().find(|check| check.state == CheckState::Problem) {
        return Ok(Err(format!("{}: {}", check.label, check.detail)));
    }

    let mut site = trial_copy(site_move, &facts).await?;
    let is_created = set_up_site::create_on_server(&mut site).await?;
    let applied = if is_created {
        domains::apply(&site, &site.aliases.0, &site.redirect_domains.0).await?
    } else {
        Err("The Shared Server couldn't create the Site.".to_owned())
    };
    let status = if applied.is_ok() {
        SetupStatus::Succeeded
    } else {
        SetupStatus::Failed
    };
    update!(site {
        setup_status: Some(status)
    })
    .await?;
    if let Err(reason) = applied {
        return Ok(Err(format!("{}\n{reason}", site.setup_output)));
    }
    log(site_move, "Created the Site on this server.").await?;

    if let Err(reason) = save_env(&site, &handover.env).await? {
        return Ok(Err(reason));
    }
    log(site_move, "Copied its .env, with this server's database settings.").await?;
    let settings = site_move::build_settings(&handover.env);
    if !settings.is_empty() {
        let line = format!(
            "Its pages are built on GitHub, which doesn't have the .env. If they use {}, add them with their values at \
             https://github.com/{}/settings/variables/actions, then push a commit.",
            settings.join(", "),
            facts.repository
        );
        log(site_move, &line).await?;
    }

    // The links are secrets: they go in on stdin and are never logged.
    let result = Process::new(["sudo", "-n", RECEIVE_SCRIPT, &site.name])
        .input(format!(
            "database={}\nfiles={}\n",
            handover.links.database, handover.links.files
        ))
        .timeout(50.minutes())
        .run()
        .await?;
    log(
        site_move,
        format!("{}{}", result.output(), result.error_output()).trim(),
    )
    .await?;
    if result.failed() {
        tracing::error!(site = %site.name, "cwh3-site-receive failed");
        return Ok(Err("The Site's data couldn't be loaded.".to_owned()));
    }

    deploy(&site, &facts).await?;

    Ok(Ok(()))
}

/// The Site as the Console knows it here, made the first time and brought up to date after that.
async fn trial_copy(site_move: &SiteMove, facts: &Facts) -> laravel::Result<Site> {
    let (domain, aliases) = facts.domains.split_first().map_or_else(
        || (String::new(), Vec::new()),
        |(main, others)| (main.clone(), others.to_vec()),
    );
    if let Some(mut site) = Site::first_where(Site::name.eq(facts.name.as_str())).await? {
        update!(site {
            repository: facts.repository.clone(),
            branch: facts.branch.clone(),
            aliases: Json(aliases),
            redirect_domains: Json(facts.redirect_domains.clone()),
            setup_status: Some(SetupStatus::Running),
            setup_output: String::new(),
        })
        .await?;
        return Ok(site);
    }

    create!(Site {
        name: facts.name.clone(),
        kind: facts.kind,
        repository: facts.repository.clone(),
        branch: facts.branch.clone(),
        domain: domain,
        aliases: Json(aliases),
        redirect_domains: Json(facts.redirect_domains.clone()),
        port: 0,
        auto_deploy: false,
        moving_from: Some(site_move.from_console.clone()),
        setup_status: Some(SetupStatus::Running),
    })
    .await
}

/// Replaces the Site's `.env` here with the other server's, without ever logging any of it.
async fn save_env(site: &Site, env: &str) -> laravel::Result<Result<(), String>> {
    let env = site_move::env_for_this_server(env, &site.name);
    if let Some(problem) = site_environment::problem_with(&env) {
        return Ok(Err(problem));
    }
    let current = process::run(["sudo", "-n", site_environment::SCRIPT, &site.name, "show"]).await?;
    if current.failed() {
        return Ok(Err("The Site's .env on this server couldn't be read.".to_owned()));
    }
    let result = Process::new([
        "sudo",
        "-n",
        site_environment::SCRIPT,
        &site.name,
        "save",
        &site_environment::sha256(&current.output()),
    ])
    .input(env)
    .timeout(2.minutes())
    .run()
    .await?;
    // It exits with an error as well when the Site doesn't answer with the new .env. On a repeated
    // copy that may only be because the data is still the old one, and the Deployment checks it.
    let is_saved = result.successful() || result.output().contains("Saved the .env.");

    Ok(if is_saved {
        Ok(())
    } else {
        Err("The Site's .env couldn't be saved on this server.".to_owned())
    })
}

/// Deploys the commit that is live on the other server, or the newest Build when that one has none.
async fn deploy(site: &Site, facts: &Facts) -> laravel::Result<()> {
    let build = match &facts.live_commit {
        Some(commit) => {
            github::Repository::connect(&facts.repository)
                .await?
                .build_of(commit, github::BUILD_ASSET, &facts.branch)
                .await?
        }
        None => None,
    };
    let deployment = create!(Deployment {
        site_id: site.id,
        kind: DeploymentKind::Deploy,
        trigger: DeploymentTrigger::Manual,
        status: DeploymentStatus::Queued,
        commit: build.map(|build| build.commit),
    })
    .await?;
    RunDeployment { deployment }.dispatch().await?;

    Ok(())
}

async fn log(site_move: &mut SiteMove, line: &str) -> laravel::Result<()> {
    if line.is_empty() {
        return Ok(());
    }
    let output = if site_move.copy_output.is_empty() {
        line.to_owned()
    } else {
        format!("{}\n{line}", site_move.copy_output)
    };

    update!(site_move { copy_output: output }).await
}

async fn finish(site_move: &mut SiteMove, status: SetupStatus, line: &str) -> laravel::Result<()> {
    log(site_move, line).await?;

    update!(site_move {
        copy_status: Some(status)
    })
    .await?;
    if site_move.is_switching() {
        switch_site_here::copied(site_move, status == SetupStatus::Succeeded).await?;
    }

    Ok(())
}
