use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::jobs::CopySiteHere;
use crate::models::{Deployment, SiteMove};
use crate::support::shared_server;
use crate::support::site_move::{self, Answer, CheckState};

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

pub async fn create() -> Page {
    inertia::render("moves/Create", props! {})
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

/// Where the move stands: waiting to be approved on the other Console, then whether this server can
/// take the Site.
pub async fn show(site_move: SiteMove) -> laravel::Result<Page> {
    let trial_copy = site_move.trial_copy().await?;
    // Not while it is copied, when the page asks for its progress every few seconds.
    let (state, facts, may_copy) = if site_move.is_copying() {
        ("copying", None, true)
    } else {
        match site_move::ask(&site_move).await {
            Answer::Waiting => ("waiting", None, false),
            Answer::Approved { facts, may_copy } => ("approved", Some(facts), may_copy),
            Answer::Ended => ("ended", None, false),
            Answer::Unreachable => ("unreachable", None, false),
        }
    };
    let checks = match &facts {
        Some(facts) => site_move::checks(&site_move, facts).await?,
        None => Vec::new(),
    };
    let deployment = match &trial_copy {
        Some(site) => {
            Deployment::query()
                .filter(Deployment::site_id.eq(site.id))
                .order_by(Deployment::id.desc())
                .first()
                .await?
        }
        None => None,
    };

    Ok(inertia::render(
        "moves/Show",
        props! {
            checks,
            deployment_status => deployment.map(|deployment| deployment.status),
            facts,
            has_trial_copy => trial_copy.is_some(),
            may_copy,
            site_move,
            state,
        },
    ))
}

/// Makes a trial copy, or replaces it with a newer one.
pub async fn copy(mut site_move: SiteMove, session: Session) -> laravel::Result<Redirect> {
    if site_move.is_copying() {
        return Ok(redirect!(show, &site_move));
    }
    let problem = match site_move::ask(&site_move).await {
        Answer::Approved { facts, may_copy: true } => site_move::checks(&site_move, &facts)
            .await?
            .into_iter()
            .find(|check| check.state == CheckState::Problem)
            .map(|check| check.detail),
        _ => Some(format!("Allow copying on {}'s Move page first.", site_move.site_name)),
    };
    match problem {
        Some(problem) => session.flash("status", problem),
        None => CopySiteHere::queue(&mut site_move).await?,
    }

    Ok(redirect!(show, &site_move))
}

/// Forgets the move here. The Site stays as it is on the other server. A trial copy has data and
/// secrets of the Site, so it is removed first, with Remove Site.
pub async fn destroy(site_move: SiteMove, session: Session) -> laravel::Result<Redirect> {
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
