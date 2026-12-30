use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::jobs::{CopySiteHere, RenewSiteKey, SwitchSiteHere};
use crate::models::{Deployment, DeploymentStatus, SetupStatus, Site, SiteMove};
use crate::support::aws::Aws;
use crate::support::site_aws::RemoveAccess;
use crate::support::site_move::{self, Answer, Check, Facts};
use crate::support::{shared_server, site_removal};

#[laravel::input]
#[validate(authenticated)]
pub struct StartMove {
    /// The other Console's address, as its Move page shows it.
    #[transform(lowercase)]
    #[validate(
        required,
        regex(r"\A(https://)?([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}/?\z")
            .message("Enter the other Console's address, like https://cloud.example.com.")
    )]
    console: String,
    #[validate(required, regex(r"\A[A-Za-z0-9_]{20,100}\z").message("Paste the whole move code."))]
    code: String,
}

/// Starts a move, and lists the ones that have started.
pub async fn create() -> laravel::Result<Page> {
    let moves = SiteMove::query().order_by(SiteMove::id.desc()).get().await?;

    Ok(inertia::render("moves/Create", props! { moves }))
}

/// Asks the other Console for the Site. Nothing is made on this server yet.
pub async fn store(Valid(form): Valid<StartMove>) -> laravel::Result<Redirect> {
    let console = form.console.trim_start_matches("https://").trim_end_matches('/');
    if shared_server::console_domain().as_deref() == Some(console) {
        invalid!(console => "That's this Console. Enter the address of the one the Site is on now.");
    }
    let connected = match site_move::connect(console, &form.code).await {
        Ok(connected) => connected,
        Err(reason) => invalid!(code => reason),
    };

    let site_move = create!(SiteMove {
        site_name: connected.site,
        from_console: console,
        token: connected.token,
    })
    .await?;

    Ok(redirect!(show, &site_move))
}

/// What switching visitors over needs besides a trial copy that works.
#[derive(serde::Serialize)]
struct SwitchOver {
    /// Whether the Console may change DNS records, with what to paste into AWS when it may not.
    aws: Option<RemoveAccess>,
    /// What else stands in the way.
    problem: Option<String>,
}

impl SwitchOver {
    async fn check(site_move: &SiteMove, facts: &Facts, can_switch: bool, is_running_there: bool) -> Self {
        let problem = if !can_switch {
            Some(format!(
                "{} can't switch a Site over yet. Update that Console first.",
                site_move.from_console
            ))
        } else if !is_running_there {
            Some(format!(
                "The Site is paused or moved already. Put it back online on {} first.",
                site_move.from_console
            ))
        } else {
            match Aws::from_config() {
                Some(aws) => match site_move::old_address(&aws, facts).await {
                    Ok(old) if shared_server::public_ipv4().await == Some(old.clone()) => {
                        Some(format!("Its Domains already point at this server ({old})."))
                    }
                    Ok(_) => None,
                    Err(problem) => Some(problem),
                },
                None => Some("This Console has no AWS key.".to_owned()),
            }
        };

        Self {
            aws: site_removal::aws_access().await,
            problem,
        }
    }

    fn is_ready(&self) -> bool {
        self.problem.is_none() && self.aws == Some(RemoveAccess::Ready)
    }
}

/// How the newest Deployment of the trial copy went.
async fn deployment_status(site: Option<&Site>) -> laravel::Result<Option<DeploymentStatus>> {
    let Some(site) = site else {
        return Ok(None);
    };
    let deployment = Deployment::query()
        .filter(Deployment::site_id.eq(site.id))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(deployment.map(|deployment| deployment.status))
}

/// Where the move stands: waiting to be approved on the other Console, whether this server can take
/// the Site, its trial copy, and switching visitors over.
pub async fn show(mut site_move: SiteMove) -> laravel::Result<Page> {
    // Not while the page asks for the new key's progress every few seconds.
    if site_move.key_status != Some(SetupStatus::Running) {
        site_move::note_removed_copy(&mut site_move).await?;
    }
    let trial_copy = site_move.trial_copy().await?;
    let deployment_status = deployment_status(trial_copy.as_ref()).await?;
    let mut checks = Vec::new();
    let mut shown_facts = None;
    let mut is_copy_allowed = false;
    let mut switch_over = None;
    // The other Console isn't asked while work is going on here, when the page asks for its progress
    // every few seconds, or about a Site that runs here.
    let state = if site_move.is_switching() {
        "switching"
    } else if site_move.switched_at.is_some() {
        "switched"
    } else if site_move.is_copying() {
        is_copy_allowed = true;
        "copying"
    } else {
        match site_move::ask(&site_move).await {
            Answer::Waiting => "waiting",
            Answer::Approved {
                facts,
                may_copy,
                switch,
                can_switch,
                ..
            } => {
                checks = site_move::checks(&site_move, &facts).await?;
                is_copy_allowed = may_copy;
                if deployment_status == Some(DeploymentStatus::Succeeded)
                    && site_move.copy_status == Some(SetupStatus::Succeeded)
                {
                    switch_over = Some(SwitchOver::check(&site_move, &facts, can_switch, switch.is_none()).await);
                }
                shown_facts = Some(facts);
                "approved"
            }
            Answer::Ended => "ended",
            Answer::Unreachable => "unreachable",
        }
    };

    let has_aws_key = site_move
        .moved_site()
        .await?
        .is_some_and(|site| site.storage_bucket.is_some() || !site.email_domains.0.is_empty());

    Ok(inertia::render(
        "moves/Show",
        props! {
            checks,
            deployment_status,
            facts => shown_facts,
            has_aws_key,
            has_trial_copy => trial_copy.is_some(),
            may_copy => is_copy_allowed,
            site_move,
            state,
            switch_over,
        },
    ))
}

/// Makes a trial copy, or replaces it with a newer one.
pub async fn copy(mut site_move: SiteMove, session: Session) -> laravel::Result<Redirect> {
    if site_move.is_copying() || site_move.is_switching() || site_move.switched_at.is_some() {
        return Ok(redirect!(show, &site_move));
    }
    let problem = match site_move::ask(&site_move).await {
        Answer::Approved {
            facts, may_copy: true, ..
        } => site_move::checks(&site_move, &facts)
            .await?
            .into_iter()
            .find(Check::is_blocking)
            .map(|check| check.detail),
        _ => Some(format!("Allow copying on {}'s Move page first.", site_move.site_name)),
    };
    match problem {
        Some(problem) => session.flash("status", problem),
        None => CopySiteHere::queue(&mut site_move).await?,
    }

    Ok(redirect!(show, &site_move))
}

/// Switches the Site's visitors over to this server. After the switch it tries again what couldn't
/// be finished.
pub async fn switch(mut site_move: SiteMove, session: Session) -> laravel::Result<Redirect> {
    if site_move.is_copying() || site_move.is_switching() {
        return Ok(redirect!(show, &site_move));
    }
    if site_move.switched_at.is_some() {
        if site_move.switch_status == Some(SetupStatus::Failed) {
            SwitchSiteHere::queue_rest(&mut site_move).await?;
        }
        return Ok(redirect!(show, &site_move));
    }

    let trial_copy = site_move.trial_copy().await?;
    let works_here = site_move.copy_status == Some(SetupStatus::Succeeded)
        && deployment_status(trial_copy.as_ref()).await? == Some(DeploymentStatus::Succeeded);
    if !works_here {
        session.flash("status", "Make a trial copy that works here first.".to_owned());
        return Ok(redirect!(show, &site_move));
    }
    let Answer::Approved {
        facts,
        may_copy: true,
        switch,
        can_switch,
        ..
    } = site_move::ask(&site_move).await
    else {
        session.flash(
            "status",
            format!("Allow copying on {}'s Move page first.", site_move.site_name),
        );
        return Ok(redirect!(show, &site_move));
    };
    let has_problem = site_move::checks(&site_move, &facts)
        .await?
        .iter()
        .any(Check::is_blocking);
    let is_ready = SwitchOver::check(&site_move, &facts, can_switch, switch.is_none())
        .await
        .is_ready();
    let old_address = match Aws::from_config() {
        Some(aws) if is_ready && !has_problem => site_move::old_address(&aws, &facts).await.ok(),
        _ => None,
    };
    match old_address {
        Some(old) => SwitchSiteHere::queue(&mut site_move, &facts, &old).await?,
        // The page says what to fix.
        _ => session.flash("status", "It can't be switched over yet.".to_owned()),
    }

    Ok(redirect!(show, &site_move))
}

/// Gives the Site that moved here a new AWS key, so the one in the copy left on the other server
/// stops working.
pub async fn renew_key(mut site_move: SiteMove) -> laravel::Result<Redirect> {
    if site_move.is_switched()
        && !matches!(
            site_move.key_status,
            Some(SetupStatus::Running | SetupStatus::Succeeded)
        )
    {
        RenewSiteKey::queue(&mut site_move).await?;
    }

    Ok(redirect!(show, &site_move))
}

/// Forgets the move here. The Site stays as it is on the other server. A trial copy has data and
/// secrets of the Site, so it is removed first, with Remove Site.
pub async fn destroy(site_move: SiteMove, session: Session) -> laravel::Result<Redirect> {
    if site_move.is_switching() || site_move.switched_at.is_some() {
        return Ok(redirect!(show, &site_move));
    }
    if site_move.is_copying() || site_move.trial_copy().await?.is_some() {
        session.flash("status", "Remove the trial copy first.".to_owned());
        return Ok(redirect!(show, &site_move));
    }
    let name = site_move.site_name.clone();
    site_move.delete().await?;
    session.flash(
        "status",
        format!("The move of {name} was cancelled. It stays where it is."),
    );

    Ok(redirect!(super::sites::create))
}
