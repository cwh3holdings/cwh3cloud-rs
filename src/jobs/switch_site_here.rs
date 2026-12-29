use std::time::Duration;

use laravel::db::Json;
use laravel::model::update;
use laravel::prelude::*;
use laravel::process::Process;
use laravel::queue::{Attempt, Queueable, job};
use laravel::time::Timestamp;

use crate::jobs::CopySiteHere;
use crate::models::{Deployment, DeploymentStatus, DnsNote, DnsOutcome, SetupStatus, Site, SiteMove, SwitchStep};
use crate::support::aws::Aws;
use crate::support::site_aws::SiteAws;
use crate::support::site_move::{self, Answer, Facts, OtherSide};
use crate::support::{caddy, console_name, route53, shared_server, site_storage};

/// How soon to look again at something this waits for.
const LOOK_AGAIN_SECONDS: i64 = 5;

/// How long the main Domain's certificate may take before the switch is undone. Caddy gives up on
/// one try after three minutes.
const CERTIFICATE_SECONDS: i64 = 200;

/// How often, 5 seconds apart, to ask the other Console whether it has done what it was asked.
const OTHER_CONSOLE_ATTEMPTS: usize = 36;

/// Switches a Site's visitors over to this server, once its trial copy works here.
///
/// The other server pauses the Site and hands over a last copy, which is loaded and deployed here.
/// Then the main Domain is pointed here, and Caddy gets its certificate. Anything that fails up to
/// there is undone: DNS goes back, and the Site goes back online on the other server. Nobody could
/// use the Site here before it had that certificate, so no data is lost.
///
/// From then on the Site runs here, and there is no way back. What is left (its queue worker,
/// scheduler and Realtime, its other Domains, passing on visitors who still reach the other server,
/// and its things in AWS) can be tried again until it works.
#[derive(Queueable)]
pub struct SwitchSiteHere {
    pub site_move: SiteMove,
}

impl SwitchSiteHere {
    /// Starts the switch with the Site's settings as they are now, while it still runs normally.
    pub async fn queue(site_move: &mut SiteMove, facts: &Facts, old_address: &str) -> laravel::Result<()> {
        update!(site_move {
            switch_status: Some(SetupStatus::Running),
            switch_step: Some(SwitchStep::Copy),
            switch_step_at: Some(laravel::now()),
            switch_output: String::new(),
            facts: Some(Json(facts.clone())),
            old_address: Some(old_address.to_owned()),
        })
        .await?;

        CopySiteHere::queue(site_move).await
    }

    /// Tries what is left after the switch again.
    pub async fn queue_rest(site_move: &mut SiteMove) -> laravel::Result<()> {
        update!(site_move {
            switch_status: Some(SetupStatus::Running)
        })
        .await?;

        go_to(site_move, SwitchStep::Settle).await
    }
}

#[job(retry_for = 2.hours(), max_errors = 1, timeout = 15.minutes())]
impl SwitchSiteHere {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let Some(mut site_move) = SiteMove::find(self.site_move.id).await? else {
            return Ok(());
        };
        if !site_move.is_switching() {
            return Ok(());
        }
        let (Some(facts), Some(old), Some(mut site)) = (
            site_move.facts.clone().map(|facts| facts.0),
            site_move.old_address.clone(),
            Site::first_where(Site::name.eq(site_move.site_name.as_str())).await?,
        ) else {
            return undo(&mut site_move, "The Site isn't on this server any more.").await;
        };

        let progress = match site_move.switch_step {
            Some(SwitchStep::Deploy) => deployed(&site).await?,
            Some(SwitchStep::Dns) => point_here(&site, &old).await,
            Some(SwitchStep::Certificate) => certificate(&site_move, &site).await,
            Some(SwitchStep::Settle) => return settle(&mut site_move, &mut site, &facts, &old).await,
            // CopySiteHere is at work, and calls `copied` when it is done.
            Some(SwitchStep::Copy) | None => return Ok(()),
        };
        match (progress, site_move.switch_step) {
            (Progress::Waits, _) => {
                attempt.release(LOOK_AGAIN_SECONDS.seconds());
                Ok(())
            }
            (Progress::Failed(reason), _) => undo(&mut site_move, &reason).await,
            (Progress::Done(line), Some(SwitchStep::Deploy)) => {
                log(&mut site_move, &line).await?;
                go_to(&mut site_move, SwitchStep::Dns).await
            }
            (Progress::Done(line), Some(SwitchStep::Dns)) => {
                log(&mut site_move, &line).await?;
                go_to(&mut site_move, SwitchStep::Certificate).await
            }
            (Progress::Done(line), _) => {
                log(&mut site_move, &line).await?;
                runs_here(&mut site_move, &mut site, &facts).await?;
                go_to(&mut site_move, SwitchStep::Settle).await
            }
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let Some(mut site_move) = SiteMove::find(self.site_move.id).await? else {
            return Ok(());
        };
        if !site_move.is_switching() {
            return Ok(());
        }
        let reason = format!("Switching stopped: {error}");
        if site_move.switched_at.is_some() {
            finish(&mut site_move, SetupStatus::Failed, &reason).await
        } else {
            undo(&mut site_move, &reason).await
        }
    }
}

enum Progress {
    Waits,
    /// Holds a line for the page.
    Done(String),
    /// Holds what went wrong.
    Failed(String),
}

/// The last copy is loaded, or couldn't be. `CopySiteHere` calls this.
pub(super) async fn copied(site_move: &mut SiteMove, is_loaded: bool) -> laravel::Result<()> {
    if is_loaded {
        log(
            site_move,
            &format!(
                "Paused the Site on {} and loaded its last copy here.",
                site_move.from_console.clone()
            ),
        )
        .await?;
        return go_to(site_move, SwitchStep::Deploy).await;
    }

    undo(
        site_move,
        "The last copy couldn't be made. What it printed is under Trial copy.",
    )
    .await
}

/// Whether the last copy's Deployment went live.
async fn deployed(site: &Site) -> laravel::Result<Progress> {
    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(match deployment.map(|deployment| deployment.status) {
        Some(DeploymentStatus::Queued | DeploymentStatus::Running) => Progress::Waits,
        Some(DeploymentStatus::Succeeded) => Progress::Done("Deployed it.".to_owned()),
        _ => Progress::Failed("The last copy couldn't be deployed. Its Deployment says why.".to_owned()),
    })
}

async fn point_here(site: &Site, old: &str) -> Progress {
    let (Some(aws), Some(ip)) = (Aws::from_config(), shared_server::public_ipv4().await) else {
        return Progress::Failed("The Console doesn't know its AWS key or this server's address.".to_owned());
    };

    match route53::move_address(&aws, &site.domain, old, &ip).await {
        Ok(()) => Progress::Done(format!("Pointed {} here.", site.domain)),
        Err(reason) => Progress::Failed(format!("{} couldn't be pointed here. {reason}", site.domain)),
    }
}

/// Whether Caddy serves the main Domain's certificate here. Asking makes Caddy get it, so nothing is
/// asked while it is at work or after it failed.
async fn certificate(site_move: &SiteMove, site: &Site) -> Progress {
    let started = site_move.switch_step_at.map_or(0, |at| at.as_second());
    let now = Timestamp::now();
    let tries = caddy::tries().await.remove(&site.domain).unwrap_or_default();
    if let Some(failure) = tries.failure().filter(|failure| failure.at.as_second() >= started) {
        return Progress::Failed(format!(
            "{} couldn't get its HTTPS certificate here. {}",
            site.domain,
            failure.error.as_deref().unwrap_or_default()
        ));
    }
    let has_logged_it = tries
        .newest
        .as_ref()
        .is_some_and(|newest| newest.error.is_none() && newest.at.as_second() >= started);
    // The handshake is what makes Caddy start on it.
    let is_served = has_logged_it
        || tries.getting_since(now).is_none()
            && caddy::certificate(&site.domain)
                .await
                .is_some_and(|certificate| certificate.is_usable());
    if is_served {
        return Progress::Done(format!("{} has its HTTPS certificate here.", site.domain));
    }
    if now.as_second() - started > CERTIFICATE_SECONDS {
        return Progress::Failed(format!(
            "{} had no HTTPS certificate here after {} minutes.",
            site.domain,
            CERTIFICATE_SECONDS / 60
        ));
    }

    Progress::Waits
}

/// From here on the Site is an ordinary one of this server's.
async fn runs_here(site_move: &mut SiteMove, site: &mut Site, facts: &Facts) -> laravel::Result<()> {
    const MOVED: &str = "Moved here with the Site.";
    let done = |is_set_up: bool| is_set_up.then_some(SetupStatus::Succeeded);
    let output = |is_set_up: bool| if is_set_up { MOVED } else { "" };
    let has_storage = facts.storage_bucket.is_some();
    let has_email = !facts.email_domains.is_empty();
    let has_cdn = has_storage && facts.cdn_distribution_id.is_some();
    update!(site {
        moving_from: None,
        auto_deploy: facts.auto_deploy,
        storage_bucket: facts.storage_bucket.clone(),
        storage_status: done(has_storage),
        storage_output: output(has_storage),
        email_domains: Json(facts.email_domains.clone()),
        email_status: done(has_email),
        email_output: output(has_email),
        cdn_domain: facts.cdn_domain.clone(),
        cdn_certificate_arn: facts.cdn_certificate_arn.clone(),
        cdn_distribution_id: facts.cdn_distribution_id.clone(),
        cdn_distribution_domain: facts.cdn_distribution_domain.clone(),
        cdn_status: done(has_cdn),
        cdn_output: output(has_cdn),
    })
    .await?;
    let main = vec![site.domain.clone()];
    note_dns(site, &main).await?;
    update!(site_move {
        switched_at: Some(laravel::now())
    })
    .await?;

    log(site_move, "The Site runs here now.").await
}

/// Everything that is left once the Site runs here. Each part is tried whether or not another one
/// failed, and is safe to repeat.
async fn settle(site_move: &mut SiteMove, site: &mut Site, facts: &Facts, old: &str) -> laravel::Result<()> {
    let mut problems = Vec::new();
    let mut off = Vec::new();

    for (is_on, script, what) in [
        (facts.realtime_enabled, "cwh3-site-realtime", "Realtime"),
        (facts.queue_enabled, "cwh3-site-queue", "the queue worker"),
        (facts.scheduler_enabled, "cwh3-site-schedule", "the scheduler"),
    ] {
        if !is_on {
            off.push(what);
            continue;
        }
        let result = Process::new(["sudo", "-n", &format!("/opt/cwh3/bin/{script}"), &site.name, "on"])
            .timeout(3.minutes())
            .run()
            .await?;
        if result.successful() {
            log(site_move, &format!("Turned on {what}.")).await?;
        } else {
            problems.push(format!(
                "Couldn't turn on {what}. {}",
                result.error_output().trim().lines().last().unwrap_or_default()
            ));
        }
    }

    if !off.is_empty() {
        let line = format!(
            "Off on {} too, so left off: {}. Each can be turned on from the Site's page.",
            site_move.from_console,
            off.join(", ")
        );
        log(site_move, &line).await?;
    }

    let aws = Aws::from_config();
    let ip = shared_server::public_ipv4().await;
    if let (Some(aws), Some(ip)) = (&aws, &ip) {
        let mut moved = Vec::new();
        for domain in site.aliases.0.iter().chain(&site.redirect_domains.0) {
            // One without a record isn't in use.
            let result = match route53::address_of(aws, domain).await {
                Ok(None) => continue,
                Ok(Some(_)) => route53::move_address(aws, domain, old, ip).await,
                Err(reason) => Err(reason),
            };
            match result {
                Ok(()) => moved.push(domain.clone()),
                Err(reason) => problems.push(format!("{domain} couldn't be pointed here. {reason}")),
            }
        }
        if !moved.is_empty() {
            // Asking for a Domain's certificate makes Caddy get it.
            caddy::certificates(moved.clone()).await;
            note_dns(site, &moved).await?;
            log(site_move, &format!("Pointed {} here.", moved.join(", "))).await?;
        }

        match forward(site_move, ip).await {
            Ok(()) => {
                let line = format!("{} passes on visitors who still go there.", site_move.from_console);
                log(site_move, &line).await?;
            }
            Err(reason) => problems.push(reason),
        }
        match adopt(aws, site).await {
            Ok(Some(line)) => log(site_move, &line).await?,
            Ok(None) => {}
            Err(reason) => problems.push(reason),
        }
    } else {
        problems.push("The Console doesn't know its AWS key or this server's address.".to_owned());
    }

    if problems.is_empty() {
        finish(site_move, SetupStatus::Succeeded, "Done.").await
    } else {
        finish(site_move, SetupStatus::Failed, &problems.join("\n")).await
    }
}

/// Has the other server pass its visitors on, and waits until it does.
async fn forward(site_move: &SiteMove, ip: &str) -> Result<(), String> {
    if matches!(
        site_move::ask(site_move).await,
        Answer::Approved {
            switch: Some(OtherSide::Forwarding),
            ..
        }
    ) {
        return Ok(());
    }
    site_move::start_forwarding(site_move, ip).await?;

    wait_for(site_move, Some(OtherSide::Forwarding)).await
}

/// Waits until the other server does `wanted` with its visitors.
async fn wait_for(site_move: &SiteMove, wanted: Option<OtherSide>) -> Result<(), String> {
    let console = &site_move.from_console;
    for attempt in 0..OTHER_CONSOLE_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        match site_move::ask(site_move).await {
            Answer::Approved { switch, .. } if switch == wanted => return Ok(()),
            Answer::Approved {
                switch_error: Some(reason),
                ..
            } => return Err(format!("{console} couldn't do its part. {reason}")),
            Answer::Ended => return Err(format!("{console} has ended this move.")),
            _ => {}
        }
    }

    Err(format!("{console} didn't do its part in time."))
}

/// Labels what the Site has in AWS as this Console's.
async fn adopt(aws: &Aws, site: &Site) -> Result<Option<String>, String> {
    let console = console_name::current().ok_or("The Console doesn't know its own name.")?;
    if let Some(bucket) = &site.storage_bucket {
        let account = SiteAws::new(aws.clone())
            .account_id()
            .await
            .map_err(|refusal| refusal.message)?;
        if *bucket != site_storage::bucket_name(site, &account) {
            return Err(format!(
                "{bucket} isn't the bucket this Site should have, so it was left alone."
            ));
        }
    }

    match console_name::adopt_site(aws, site, &console).await {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some("Took over what the Site has in AWS.".to_owned())),
        Err(refusal) => Err(format!(
            "Couldn't take over what the Site has in AWS. {}",
            refusal.message
        )),
    }
}

/// Notes that Route 53 points these Domains here, so Remove Site offers to remove the records.
async fn note_dns(site: &mut Site, domains: &[String]) -> laravel::Result<()> {
    let mut notes = site.dns_notes.0.clone();
    for domain in domains {
        notes.insert(
            domain.clone(),
            DnsNote {
                outcome: DnsOutcome::Added,
                reason: None,
                at: Timestamp::now(),
            },
        );
    }

    update!(site { dns_notes: Json(notes) }).await
}

/// Puts everything back as it was: DNS first, then the Site on the other server.
async fn undo(site_move: &mut SiteMove, reason: &str) -> laravel::Result<()> {
    log(site_move, reason).await?;

    let is_dns_touched = matches!(site_move.switch_step, Some(SwitchStep::Dns | SwitchStep::Certificate));
    let main = site_move
        .facts
        .as_ref()
        .and_then(|facts| facts.0.domains.first().cloned());
    if is_dns_touched && let (Some(domain), Some(old)) = (main, site_move.old_address.clone()) {
        let result = match (Aws::from_config(), shared_server::public_ipv4().await) {
            (Some(aws), Some(ip)) => route53::move_address(&aws, &domain, &ip, &old).await,
            _ => Err("The Console doesn't know its AWS key or this server's address.".to_owned()),
        };
        let line = match result {
            Ok(()) => format!("{domain} points at {old} again."),
            Err(problem) => format!("Point {domain} back at {old} in Route 53 yourself. {problem}"),
        };
        log(site_move, &line).await?;
    }

    let resumed = match resume(site_move).await {
        Ok(()) => wait_for(site_move, None).await,
        Err(problem) => Err(problem),
    };
    let line = match resumed {
        Ok(()) => format!("The Site runs on {} again, as before.", site_move.from_console),
        Err(problem) => format!(
            "{problem} Open the Site's Move page on {} and make sure that it is back online there.",
            site_move.from_console
        ),
    };
    finish(site_move, SetupStatus::Failed, &line).await
}

/// Asks the other Console to put the Site back online. It refuses while it still makes a copy, so
/// this asks again for a while.
async fn resume(site_move: &SiteMove) -> Result<(), String> {
    let mut problem = String::new();
    for attempt in 0..OTHER_CONSOLE_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        match site_move::resume(site_move).await {
            Ok(()) => return Ok(()),
            Err(reason) => problem = reason,
        }
    }

    Err(problem)
}

async fn go_to(site_move: &mut SiteMove, step: SwitchStep) -> laravel::Result<()> {
    update!(site_move {
        switch_step: Some(step),
        switch_step_at: Some(laravel::now()),
    })
    .await?;
    SwitchSiteHere {
        site_move: site_move.clone(),
    }
    .dispatch()
    .await?;

    Ok(())
}

async fn log(site_move: &mut SiteMove, line: &str) -> laravel::Result<()> {
    let output = if site_move.switch_output.is_empty() {
        line.to_owned()
    } else {
        format!("{}\n{line}", site_move.switch_output)
    };

    update!(site_move { switch_output: output }).await
}

async fn finish(site_move: &mut SiteMove, status: SetupStatus, line: &str) -> laravel::Result<()> {
    log(site_move, line).await?;

    update!(site_move {
        switch_status: Some(status)
    })
    .await
}
