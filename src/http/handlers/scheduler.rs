use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;

use crate::models::Site;
use crate::support::background::{self, ScheduleStatus};

const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-schedule";
const COMMAND_SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-command";

/// Whether the Site's scheduler is on, its last run, and the tasks the live Release schedules.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    Ok(inertia::render(
        "sites/Scheduler",
        props! {
            scheduler => status(&site).await?,
            tasks => tasks(&site).await?,
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SwitchScheduler {
    #[validate(required, regex(r"\A(on|off)\z"))]
    action: String,
}

/// Turns the Site's scheduler on or off.
pub async fn update(site: Site, session: Session, Valid(form): Valid<SwitchScheduler>) -> laravel::Result<Redirect> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, &form.action])
        .timeout(1.minutes())
        .run()
        .await?;
    session.flash(
        "status",
        super::script_message(&result, "The Shared Server couldn't switch the scheduler."),
    );

    Ok(redirect!(show, &site))
}

/// The scheduler's status, or `None` when the Shared Server couldn't report it.
async fn status(site: &Site) -> laravel::Result<Option<ScheduleStatus>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "status"])
        .timeout(30.seconds())
        .run()
        .await?;

    Ok(result
        .successful()
        .then(|| background::schedule_status(&result.output())))
}

/// What `schedule:list` prints for the live Release, or `None` when it couldn't run.
async fn tasks(site: &Site) -> laravel::Result<Option<String>> {
    if site.live_release.is_none() {
        return Ok(None);
    }
    let result = Process::new(["sudo", "-n", COMMAND_SCRIPT, &site.name, "schedule:list"])
        .timeout(1.minutes())
        .run()
        .await?;

    Ok(result.successful().then(|| result.output().trim_end().to_owned()))
}
