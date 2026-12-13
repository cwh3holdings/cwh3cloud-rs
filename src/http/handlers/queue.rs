use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::background::{self, QueueStatus};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-queue";

/// Whether the Site's queue worker is on, and how many jobs wait or failed.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "sites/Queue",
        props! {
            status => status(&site).await?,
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SwitchWorker {
    #[validate(required, regex(r"\A(on|off)\z"))]
    action: String,
}

/// Turns the Site's queue worker on or off.
pub async fn update(site: Site, session: Session, Valid(form): Valid<SwitchWorker>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &form.action])
        .timeout(1.minutes())
        .run()
        .await?;
    session.flash(
        "status",
        super::script_message(&result, "The Shared Server couldn't switch the queue worker."),
    );

    Ok(redirect!(show, &site))
}

/// The worker's status, or `None` when the Shared Server couldn't report it.
async fn status(site: &Site) -> laravel::Result<Option<QueueStatus>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "status"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result.successful().then(|| background::queue_status(&result.output())))
}
