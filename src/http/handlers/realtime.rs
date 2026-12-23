use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::{SetupStatus, Site};
use crate::support::background;

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-realtime";

/// Whether the Site's Realtime is on, how many clients are connected, and what they connect with.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "sites/Realtime",
        props! {
            can_use_realtime => site.setup_status == Some(SetupStatus::Succeeded),
            realtime => background::realtime(&site).await?,
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SwitchRealtime {
    #[validate(required, regex(r"\A(on|off)\z"))]
    action: String,
}

/// Turns the Site's Realtime on or off, or sets it up again. The Site restarts to read its new `.env`.
pub async fn update(site: Site, session: Session, Valid(form): Valid<SwitchRealtime>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    if site.setup_status != Some(SetupStatus::Succeeded) {
        session.flash(
            "status",
            "Realtime can be turned on once the Site itself has been set up.".to_owned(),
        );
        return Ok(redirect!(show, &site));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &form.action])
        .timeout(3.minutes())
        .run()
        .await?;
    session.flash(
        "status",
        super::script_message(&result, "The Shared Server couldn't switch Realtime."),
    );

    Ok(redirect!(show, &site))
}
