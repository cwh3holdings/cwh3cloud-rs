use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::models::SiteMove;
use crate::support::shared_server;
use crate::support::site_move::{self, Answer};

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
    let (state, facts) = match site_move::ask(&site_move).await {
        Answer::Waiting => ("waiting", None),
        Answer::Approved(facts) => ("approved", Some(facts)),
        Answer::Ended => ("ended", None),
        Answer::Unreachable => ("unreachable", None),
    };
    let checks = match &facts {
        Some(facts) => site_move::checks(facts).await?,
        None => Vec::new(),
    };

    Ok(inertia::render(
        "moves/Show",
        props! { checks, facts, site_move, state },
    ))
}

/// Forgets the move here. The Site stays as it is on the other server.
pub async fn destroy(site_move: SiteMove, session: Session) -> laravel::Result<Redirect> {
    let name = site_move.site_name.clone();
    site_move.delete().await?;
    session.flash(
        "status",
        format!("The move of {name} was cancelled. It stays where it is."),
    );

    Ok(redirect!(super::sites::create))
}
